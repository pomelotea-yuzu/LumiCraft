// C16 · 进程内 Apple Vision 形变观测桥接（人脸关键点 + 人体姿态）。
//
// 只接收方向已校正的 SDR RGBA 代理；只交付有界数量的**归一化观测点**与置信度，
// Vision 对象不跨此边界。五个规范锚点的派生在 Rust 侧完成（可测、可注入供应者）。
// 部署目标保持 13.0，新类只在 @available 门后动态解析，Vision 弱链接。

#import <Foundation/Foundation.h>
#import <CoreGraphics/CoreGraphics.h>
#import <Vision/Vision.h>

#include <stdint.h>

// 观测点编码：五个特征各取稳定代表点，外加肩髋用于腰带/躯干轴。
// 0 leftEye, 1 rightEye, 2 nose, 3 lips, 4 jaw,
// 5 leftShoulder, 6 rightShoulder, 7 leftHip, 8 rightHip
typedef struct {
    float x;            // 归一化，Vision 原点左下
    float y;
    float confidence;
    uint32_t part;      // 上面的编码
} lc_warp_point;

static void lc_warp_emit(lc_warp_point *out, uint32_t cap, uint32_t *count,
                         uint32_t part, CGPoint p, float confidence) {
    if (*count >= cap) return;
    out[*count].x = (float)p.x;
    out[*count].y = (float)p.y;
    out[*count].confidence = confidence;
    out[*count].part = part;
    *count += 1;
}

static CGPoint lc_warp_mean(const CGPoint *points, NSUInteger count) {
    CGPoint sum = CGPointMake(0.0, 0.0);
    for (NSUInteger i = 0; i < count; i++) {
        sum.x += points[i].x;
        sum.y += points[i].y;
    }
    if (count == 0) return sum;
    return CGPointMake(sum.x / (CGFloat)count, sum.y / (CGFloat)count);
}

// 返回：0 成功；1 不可用；2 无人物观测；3 处理失败；4 观测不足；5 多人。
int32_t lc_vision_warp_observe(const uint8_t *rgba, uint32_t width, uint32_t height,
                               uint32_t capacity, lc_warp_point *out, uint32_t *out_count,
                               uint32_t *face_count, uint32_t *body_count,
                               uint32_t *revision) {
    if (out_count != NULL) *out_count = 0;
    if (face_count != NULL) *face_count = 0;
    if (body_count != NULL) *body_count = 0;
    if (revision != NULL) *revision = 0;
    if (rgba == NULL || width == 0 || height == 0 || out == NULL || out_count == NULL
        || capacity < 9) {
        return 3;
    }
    if (@available(macOS 13.0, *)) {
        Class face_class = NSClassFromString(@"VNDetectFaceLandmarksRequest");
        Class body_class = NSClassFromString(@"VNDetectHumanBodyPoseRequest");
        if (face_class == Nil || body_class == Nil) return 1;
        if (revision != NULL) *revision = 1;
        @autoreleasepool {
            NSError *error = nil;
            CGColorSpaceRef space = CGColorSpaceCreateDeviceRGB();
            CGContextRef context = CGBitmapContextCreate(
                (void *)rgba, width, height, 8, (size_t)width * 4, space,
                kCGBitmapByteOrder32Big | kCGImageAlphaPremultipliedLast);
            CGColorSpaceRelease(space);
            if (context == NULL) return 3;
            CGImageRef image = CGBitmapContextCreateImage(context);
            CGContextRelease(context);
            if (image == NULL) return 3;
            VNImageRequestHandler *handler =
                [[VNImageRequestHandler alloc] initWithCGImage:image options:@{}];
            CGImageRelease(image);

            VNDetectFaceLandmarksRequest *face_req = [[face_class alloc] init];
            face_req.revision = 3;
            VNDetectHumanBodyPoseRequest *body_req = [[body_class alloc] init];
            body_req.revision = 1;
            if (![handler performRequests:@[ face_req, body_req ] error:&error]) return 3;

            NSArray<VNFaceObservation *> *faces = face_req.results;
            NSArray<VNHumanBodyPoseObservation *> *bodies = body_req.results;
            if (face_count != NULL) *face_count = (uint32_t)faces.count;
            if (body_count != NULL) *body_count = (uint32_t)bodies.count;
            if (faces.count > 1 || bodies.count > 1) return 5;
            if (faces.count == 0 && bodies.count == 0) return 2;

            VNFaceObservation *face = faces.firstObject;
            VNFaceLandmarks2D *lm = face.landmarks;
            if (lm != nil) {
                float face_conf = face.confidence;

                // 归一化到整图：Vision 的 landmark 归一化点在人脸框内。
                CGRect box = face.boundingBox;
                CGPoint (^to_image)(CGPoint) = ^CGPoint(CGPoint p) {
                    return CGPointMake(box.origin.x + p.x * box.size.width,
                                       box.origin.y + p.y * box.size.height);
                };

                if (lm.leftEye.pointCount > 0) {
                    lc_warp_emit(out, capacity, out_count, 0,
                                 to_image(lc_warp_mean(lm.leftEye.normalizedPoints,
                                                       lm.leftEye.pointCount)), face_conf);
                }
                if (lm.rightEye.pointCount > 0) {
                    lc_warp_emit(out, capacity, out_count, 1,
                                 to_image(lc_warp_mean(lm.rightEye.normalizedPoints,
                                                       lm.rightEye.pointCount)), face_conf);
                }
                if (lm.nose.pointCount > 0) {
                    lc_warp_emit(out, capacity, out_count, 2,
                                 to_image(lm.nose.normalizedPoints[lm.nose.pointCount - 1]), face_conf);
                }
                if (lm.outerLips.pointCount > 0) {
                    lc_warp_emit(out, capacity, out_count, 3,
                                 to_image(lc_warp_mean(lm.outerLips.normalizedPoints,
                                                       lm.outerLips.pointCount)), face_conf);
                }
                if (lm.faceContour.pointCount > 0) {
                    // 下颌最低点（Vision y 向上，取最小 y）
                    CGPoint jaw = lm.faceContour.normalizedPoints[0];
                    for (NSUInteger i = 1; i < lm.faceContour.pointCount; i++) {
                        if (lm.faceContour.normalizedPoints[i].y < jaw.y) {
                            jaw = lm.faceContour.normalizedPoints[i];
                        }
                    }
                    lc_warp_emit(out, capacity, out_count, 4, to_image(jaw), face_conf);
                }
            }

            if (bodies.count == 1) {
                VNHumanBodyPoseObservation *body = bodies[0];
                NSArray<VNRecognizedPointKey> *available = body.availableJointNames;
                VNRecognizedPoint * (^get)(NSString *) = ^VNRecognizedPoint *(NSString *name) {
                    if (![available containsObject:name]) return nil;
                    return [body recognizedPointForKey:name error:nil];
                };
                VNRecognizedPoint *ls = get(@"left_shoulder_1_joint");
                VNRecognizedPoint *rs = get(@"right_shoulder_1_joint");
                VNRecognizedPoint *lh = get(@"left_upLeg_joint");
                VNRecognizedPoint *rh = get(@"right_upLeg_joint");
                if (ls != nil && rs != nil) {
                    lc_warp_emit(out, capacity, out_count, 5, ls.location, ls.confidence);
                    lc_warp_emit(out, capacity, out_count, 6, rs.location, rs.confidence);
                }
                if (lh != nil && rh != nil) {
                    lc_warp_emit(out, capacity, out_count, 7, lh.location, lh.confidence);
                    lc_warp_emit(out, capacity, out_count, 8, rh.location, rh.confidence);
                }
            }
            return *out_count > 0 ? 0 : 4;
        }
    }
    return 1;
}

int32_t lc_vision_warp_capabilities(uint32_t *revision) {
    if (revision != NULL) *revision = 0;
    if (@available(macOS 13.0, *)) {
        if (NSClassFromString(@"VNDetectFaceLandmarksRequest") == Nil
            || NSClassFromString(@"VNDetectHumanBodyPoseRequest") == Nil) {
            return 1;
        }
        if (revision != NULL) *revision = 1;
        return 0;
    }
    return 1;
}

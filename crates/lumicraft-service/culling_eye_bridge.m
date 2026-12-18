// C28 · 进程内 Apple Vision 眼部轮廓观测桥接（单人闭眼建议专用）。
//
// 与 C16 warp 桥分开：这里单独执行 VNDetectFaceLandmarksRequest，显式锁定
// revision 3 + 76 点 constellation，运行时查支持能力，不静默回退。只交付
// 有界的：原始脸观测数、脸置信度、左右眼各 6 个脸框相对轮廓点与逐点精度标志。
// 不写人脸框/轮廓到磁盘或日志，不用身份识别，不随包新增模型。Vision 弱链接，
// 部署目标保持 13.0，新类只在 @available 门后动态解析。

#import <Foundation/Foundation.h>
#import <CoreGraphics/CoreGraphics.h>
#import <Vision/Vision.h>

#include <stdint.h>

// 左右眼各 6 点，脸框相对归一化（Vision 原点左下）。
#define LC_EYE_POINTS 6
typedef struct {
    float left[LC_EYE_POINTS][2];
    float right[LC_EYE_POINTS][2];
    uint8_t left_precision;   // 逐点精度是否全部可用
    uint8_t right_precision;
    float face_confidence;
    int32_t revision;         // 实际使用的 revision
    int32_t constellation;    // 实际使用的 constellation（2 = 76 点）
} lc_eye_result;

// 返回码：0 成功（含无脸/多脸，结果与 face_count 一起交回）；1 能力不可用；
// 2 处理失败；3 代理形状非法。
// raw_face_count 是眼部筛选之前的原始脸观测数，供单脸门使用。
int32_t lc_vision_eye_observe(const uint8_t *rgba, uint32_t width, uint32_t height,
                              lc_eye_result *result, uint32_t *raw_face_count) {
    if (result == NULL || raw_face_count == NULL) return 3;
    *raw_face_count = 0;
    if (rgba == NULL || width == 0 || height == 0) return 3;
    if (@available(macOS 13.0, *)) {
        Class face_class = NSClassFromString(@"VNDetectFaceLandmarksRequest");
        if (face_class == Nil) return 1;
        // 运行时能力门：锁定组合必须被支持，不静默换 revision/constellation。
        if (![face_class revision:3 supportsConstellation:VNRequestFaceLandmarksConstellation76Points]) {
            return 1;
        }
        @autoreleasepool {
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

            VNDetectFaceLandmarksRequest *request = [[face_class alloc] init];
            request.revision = 3;
            request.constellation = VNRequestFaceLandmarksConstellation76Points;
            NSError *error = nil;
            if (![handler performRequests:@[ request ] error:&error]) return 2;

            NSArray<VNFaceObservation *> *faces = request.results ?: @[];
            *raw_face_count = (uint32_t)faces.count;
            result->revision = (int32_t)request.revision;
            result->constellation = (int32_t)request.constellation;
            result->face_confidence = 0.0f;
            result->left_precision = 0;
            result->right_precision = 0;
            // 只取单脸；多脸/无脸仍把原始计数交回，由 Rust 单脸门决定不判。
            if (faces.count != 1) return 0;
            VNFaceObservation *face = faces.firstObject;
            result->face_confidence = face.confidence;
            VNFaceLandmarks2D *lm = face.landmarks;
            if (lm == nil) return 0;

            VNFaceLandmarkRegion2D *eyes[2] = { lm.leftEye, lm.rightEye };
            for (int side = 0; side < 2; side++) {
                VNFaceLandmarkRegion2D *r = eyes[side];
                if (r == nil || r.pointCount != LC_EYE_POINTS) continue;
                const CGPoint *pts = r.normalizedPoints;
                if (pts == NULL) continue;
                float (*dst)[2] = (side == 0) ? result->left : result->right;
                for (int k = 0; k < LC_EYE_POINTS; k++) {
                    dst[k][0] = (float)pts[k].x;
                    dst[k][1] = (float)pts[k].y;
                }
                NSArray<NSNumber *> *prec = r.precisionEstimatesPerPoint;
                uint8_t ok = (prec != nil && prec.count == LC_EYE_POINTS) ? 1 : 0;
                if (side == 0) result->left_precision = ok;
                else result->right_precision = ok;
            }
            return 0;
        }
    }
    return 1;
}

// V3-13/2.5 · 多脸眼部观测：每脸给脸框、置信度与左右眼各 6 点（脸框相对归一化）。
// 脸框归一化坐标原点左下，与 normalizedPoints 同一坐标系，供 Rust 换到图像坐标定位。
#define LC_MAX_FACES 8
typedef struct {
    float left[LC_EYE_POINTS][2];
    float right[LC_EYE_POINTS][2];
    uint8_t left_precision;
    uint8_t right_precision;
    float face_confidence;
    float box[4]; // x, y, width, height（归一化，原点左下）
} lc_face_eyes;

// 返回码同 lc_vision_eye_observe：0 成功（含无脸），1 能力不可用，2 处理失败，3 形状非法。
// face_count 输出实际写入 face_eyes 的脸数（上限 LC_MAX_FACES），raw_face_count 是筛选前原始计数。
int32_t lc_vision_eye_observe_faces(const uint8_t *rgba, uint32_t width, uint32_t height,
                                    lc_face_eyes *face_eyes, uint32_t cap,
                                    uint32_t *face_count, uint32_t *raw_face_count) {
    if (face_eyes == NULL || face_count == NULL || raw_face_count == NULL) return 3;
    *face_count = 0;
    *raw_face_count = 0;
    if (rgba == NULL || width == 0 || height == 0) return 3;
    if (@available(macOS 13.0, *)) {
        Class face_class = NSClassFromString(@"VNDetectFaceLandmarksRequest");
        if (face_class == Nil) return 1;
        if (![face_class revision:3 supportsConstellation:VNRequestFaceLandmarksConstellation76Points]) {
            return 1;
        }
        @autoreleasepool {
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
            VNDetectFaceLandmarksRequest *request = [[face_class alloc] init];
            request.revision = 3;
            request.constellation = VNRequestFaceLandmarksConstellation76Points;
            NSError *error = nil;
            if (![handler performRequests:@[ request ] error:&error]) return 2;

            NSArray<VNFaceObservation *> *faces = request.results ?: @[];
            *raw_face_count = (uint32_t)faces.count;
            uint32_t written = 0;
            for (VNFaceObservation *face in faces) {
                if (written >= cap || written >= LC_MAX_FACES) break;
                lc_face_eyes *dst = &face_eyes[written];
                dst->face_confidence = face.confidence;
                CGRect b = face.boundingBox;
                dst->box[0] = (float)b.origin.x;
                dst->box[1] = (float)b.origin.y;
                dst->box[2] = (float)b.size.width;
                dst->box[3] = (float)b.size.height;
                dst->left_precision = 0;
                dst->right_precision = 0;
                VNFaceLandmarks2D *lm = face.landmarks;
                if (lm != nil) {
                    VNFaceLandmarkRegion2D *eyes[2] = { lm.leftEye, lm.rightEye };
                    for (int side = 0; side < 2; side++) {
                        VNFaceLandmarkRegion2D *r = eyes[side];
                        if (r == nil || r.pointCount != LC_EYE_POINTS) continue;
                        const CGPoint *pts = r.normalizedPoints;
                        if (pts == NULL) continue;
                        float (*dest)[2] = (side == 0) ? dst->left : dst->right;
                        for (int k = 0; k < LC_EYE_POINTS; k++) {
                            dest[k][0] = (float)pts[k].x;
                            dest[k][1] = (float)pts[k].y;
                        }
                        NSArray<NSNumber *> *prec = r.precisionEstimatesPerPoint;
                        uint8_t ok = (prec != nil && prec.count == LC_EYE_POINTS) ? 1 : 0;
                        if (side == 0) dst->left_precision = ok;
                        else dst->right_precision = ok;
                    }
                }
                written += 1;
            }
            *face_count = written;
            return 0;
        }
    }
    return 1;
}

// 能力查询：锁定组合 rev3/76 是否可用，返回实际 revision 与 constellation。
int32_t lc_vision_eye_capabilities(int32_t *revision, int32_t *constellation) {
    if (revision != NULL) *revision = 0;
    if (constellation != NULL) *constellation = 0;
    if (@available(macOS 13.0, *)) {
        if (NSClassFromString(@"VNDetectFaceLandmarksRequest") == Nil) return 1;
        if (![VNDetectFaceLandmarksRequest revision:3
                supportsConstellation:VNRequestFaceLandmarksConstellation76Points]) return 1;
        if (revision != NULL) *revision = 3;
        if (constellation != NULL) *constellation = 2;
        return 0;
    }
    return 1;
}

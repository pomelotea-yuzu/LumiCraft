// C15 · 进程内 Apple Vision 人脸关键点桥接。
//
// 只接收方向已校正的 SDR RGBA 代理；只交付有界数量的归一化关键点与置信度，
// Vision 对象不跨此边界。部署目标保持 13.0，新类只在可用性门后动态解析，
// Vision 框架沿用 C14 的弱链接设置。

#import <Foundation/Foundation.h>
#import <CoreGraphics/CoreGraphics.h>
#import <Vision/Vision.h>

#include <stdint.h>
#include <string.h>

typedef struct {
    float x;
    float y;
    float width;
    float height;
    float confidence;
    float roll;
} lc_skin_face;

typedef void (*lc_skin_point_cb)(uint32_t face, uint32_t part, uint32_t index,
                                 float x, float y, void *ctx);

// parts: 0 faceContour, 1 leftEye, 2 rightEye, 3 leftEyebrow, 4 rightEyebrow,
// 5 outerLips, 6 innerLips, 7 nose, 8 noseCrest, 9 medianLine,
// 10 leftPupil, 11 rightPupil
static int32_t lc_skin_emit_points(VNFaceObservation *observation,
                                   uint32_t face, lc_skin_point_cb callback, void *ctx) {
    VNFaceLandmarks2D *landmarks = observation.landmarks;
    if (landmarks == NULL) {
        return 5;
    }
    VNFaceLandmarkRegion2D *regions[] = {
        landmarks.faceContour, landmarks.leftEye, landmarks.rightEye,
        landmarks.leftEyebrow, landmarks.rightEyebrow, landmarks.outerLips,
        landmarks.innerLips, landmarks.nose, landmarks.noseCrest,
        landmarks.medianLine, landmarks.leftPupil, landmarks.rightPupil,
    };
    for (uint32_t part = 0; part < 12; part++) {
        VNFaceLandmarkRegion2D *region = regions[part];
        if (region == NULL) {
            continue;
        }
        const CGPoint *points = region.normalizedPoints;
        for (NSUInteger i = 0; i < region.pointCount; i++) {
            callback(face, part, (uint32_t)i, (float)points[i].x, (float)points[i].y, ctx);
        }
    }
    return 0;
}

int32_t lc_vision_face_landmarks(const uint8_t *rgba, uint32_t width, uint32_t height,
                                 uint32_t capacity, lc_skin_face *out, uint32_t *out_count,
                                 lc_skin_point_cb callback, void *ctx) {
    if (out_count != NULL) {
        *out_count = 0;
    }
    if (rgba == NULL || width == 0 || height == 0 || out == NULL || out_count == NULL
        || callback == NULL || capacity == 0) {
        return 3;
    }
    if (@available(macOS 13.0, *)) {
        Class request_class = NSClassFromString(@"VNDetectFaceLandmarksRequest");
        if (request_class == Nil) {
            return 1;
        }
        @autoreleasepool {
            NSError *error = nil;
            CGColorSpaceRef space = CGColorSpaceCreateDeviceRGB();
            CGContextRef context = CGBitmapContextCreate(
                (void *)rgba, width, height, 8, (size_t)width * 4, space,
                kCGBitmapByteOrder32Big | kCGImageAlphaPremultipliedLast);
            CGColorSpaceRelease(space);
            if (context == NULL) {
                return 3;
            }
            CGImageRef image = CGBitmapContextCreateImage(context);
            CGContextRelease(context);
            if (image == NULL) {
                return 3;
            }
            VNImageRequestHandler *handler =
                [[VNImageRequestHandler alloc] initWithCGImage:image options:@{}];
            CGImageRelease(image);
            VNDetectFaceLandmarksRequest *request = [[request_class alloc] init];
            request.revision = 3;
            if (![handler performRequests:@[ request ] error:&error]) {
                return 3;
            }
            NSArray<VNFaceObservation *> *results = request.results;
            if (results.count == 0) {
                return 2;
            }
            uint32_t count = (uint32_t)MIN(results.count, capacity);
            for (uint32_t i = 0; i < count; i++) {
                VNFaceObservation *observation = results[i];
                CGRect box = observation.boundingBox;
                out[i].x = (float)box.origin.x;
                out[i].y = (float)box.origin.y;
                out[i].width = (float)box.size.width;
                out[i].height = (float)box.size.height;
                out[i].confidence = observation.confidence;
                out[i].roll = observation.roll != nil ? [observation.roll floatValue] : 0.0f;
                int32_t code = lc_skin_emit_points(observation, i, callback, ctx);
                if (code != 0) {
                    return code;
                }
            }
            *out_count = count;
            return results.count > capacity ? 4 : 0;
        }
    }
    return 1;
}

int32_t lc_vision_face_capabilities(uint32_t *revision) {
    if (revision != NULL) {
        *revision = 0;
    }
    if (@available(macOS 13.0, *)) {
        if (NSClassFromString(@"VNDetectFaceLandmarksRequest") == Nil) {
            return 1;
        }
        if (revision != NULL) {
            *revision = 1;
        }
        return 0;
    }
    return 1;
}

// C14 · 进程内 Apple Vision 人物实例分割桥接。
//
// 只接收方向已校正的 SDR RGBA 代理，只向调用方交付低分辨率单实例覆盖；
// Vision 对象不跨此边界。部署目标保持 13.0，新类只在可用性门后走
// NSClassFromString 动态解析，Vision 框架弱链接。

#import <Foundation/Foundation.h>
#import <CoreGraphics/CoreGraphics.h>
#import <CoreVideo/CoreVideo.h>
#import <Vision/Vision.h>

#include <math.h>
#include <stdio.h>
#include <stdint.h>
#include <string.h>

typedef struct {
    uint32_t instance;
    uint32_t width;
    uint32_t height;
    uint32_t x0;
    uint32_t y0;
    uint32_t x1;
    uint32_t y1;
    float coverage;
} lc_vision_candidate;

typedef void (*lc_vision_mask_cb)(uint32_t instance, uint32_t width, uint32_t height,
                                  const float *samples, void *ctx);

static int32_t lc_vision_write_version(char *out, size_t cap, const char *tag) {
    if (out == NULL || cap == 0) {
        return 0;
    }
    NSString *os = [NSProcessInfo processInfo].operatingSystemVersionString;
    NSString *text = [NSString stringWithFormat:@"%@/os/%@", @(tag), os];
    const char *bytes = [text UTF8String];
    size_t len = strlen(bytes);
    if (len >= cap) {
        len = cap - 1;
    }
    memcpy(out, bytes, len);
    out[len] = '\0';
    return 0;
}

int32_t lc_vision_capabilities(char *version_out, size_t cap, uint32_t *revision) {
    if (revision != NULL) {
        *revision = 0;
    }
    if (@available(macOS 14.0, *)) {
        Class request_class = NSClassFromString(@"VNGeneratePersonInstanceMaskRequest");
        if (request_class == Nil) {
            lc_vision_write_version(version_out, cap, "vision.unavailable");
            return 1;
        }
        if (revision != NULL) {
            *revision = 1;
        }
        lc_vision_write_version(version_out, cap, "vision.instance.rev1");
        return 0;
    }
    lc_vision_write_version(version_out, cap, "vision.unsupported-os");
    return 1;
}

static BOOL lc_valid_mask_buffer(CVPixelBufferRef buffer, uint32_t *width, uint32_t *height) {
    if (buffer == NULL) {
        return NO;
    }
    if (CVPixelBufferGetPixelFormatType(buffer) != kCVPixelFormatType_OneComponent32Float) {
        return NO;
    }
    size_t w = CVPixelBufferGetWidth(buffer);
    size_t h = CVPixelBufferGetHeight(buffer);
    if (w == 0 || h == 0 || w > UINT32_MAX || h > UINT32_MAX) {
        return NO;
    }
    *width = (uint32_t)w;
    *height = (uint32_t)h;
    return YES;
}

// 读一行连续 f32；Vision 返回的行步长可能大于 width。CoreVideo 栅格按左上原点解释。
static BOOL lc_copy_rows(CVPixelBufferRef buffer, uint32_t width, uint32_t height, float *out) {
    if (CVPixelBufferLockBaseAddress(buffer, kCVPixelBufferLock_ReadOnly) != kCVReturnSuccess) {
        return NO;
    }
    const uint8_t *base = (const uint8_t *)CVPixelBufferGetBaseAddress(buffer);
    size_t stride = CVPixelBufferGetBytesPerRow(buffer);
    BOOL ok = base != NULL && stride >= (size_t)width * sizeof(float);
    if (ok) {
        for (uint32_t row = 0; row < height; row++) {
            memcpy(out + (size_t)row * width, base + (size_t)row * stride,
                   (size_t)width * sizeof(float));
        }
    }
    CVPixelBufferUnlockBaseAddress(buffer, kCVPixelBufferLock_ReadOnly);
    return ok;
}

int32_t lc_vision_segment(const uint8_t *rgba, uint32_t width, uint32_t height,
                          uint32_t max_candidates, lc_vision_mask_cb callback, void *ctx,
                          lc_vision_candidate *out, uint32_t *out_count) {
    if (out_count != NULL) {
        *out_count = 0;
    }
    if (rgba == NULL || width == 0 || height == 0 || callback == NULL || out == NULL
        || out_count == NULL || max_candidates == 0) {
        return 3;
    }
    if (@available(macOS 14.0, *)) {
        Class request_class = NSClassFromString(@"VNGeneratePersonInstanceMaskRequest");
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

            VNGeneratePersonInstanceMaskRequest *request = [[request_class alloc] init];
            request.revision = 1;
            if (![handler performRequests:@[ request ] error:&error]) {
                return 3;
            }
            NSArray<VNInstanceMaskObservation *> *results = request.results;
            if (results.count == 0) {
                return 2; // 未检出
            }
            VNInstanceMaskObservation *observation = results.firstObject;
            NSIndexSet *instances = observation.allInstances;

            // 逐前景实例分别生成蒙版：每个实例一次回调 + 一条候选元数据，
            // 调用方按 instance 配对。背景索引 0 跳过；超过 max_candidates 的实例
            // 不声明（明确上限，不替用户挑人），已声明实例照常返回。
            uint32_t declared = 0;
            for (NSUInteger instance = [instances firstIndex]; instance != NSNotFound;
                 instance = [instances indexGreaterThanIndex:instance]) {
                if (instance == 0) {
                    continue; // 背景索引
                }
                if (declared >= max_candidates) {
                    break;
                }
                NSError *mask_error = nil;
                CVPixelBufferRef mask = [observation generateMaskForInstances:
                    [NSIndexSet indexSetWithIndex:instance] error:&mask_error];
                uint32_t mask_width = 0;
                uint32_t mask_height = 0;
                if (!lc_valid_mask_buffer(mask, &mask_width, &mask_height)) {
                    if (mask != NULL) { CVPixelBufferRelease(mask); }
                    return 5; // 实例蒙版不可用：整批失败，不让部分实例冒充完整结果
                }
                size_t count = (size_t)mask_width * (size_t)mask_height;
                if (count == 0 || count > SIZE_MAX / sizeof(float)) {
                    CVPixelBufferRelease(mask);
                    return 5;
                }
                float *samples = (float *)malloc(count * sizeof(float));
                if (samples == NULL || !lc_copy_rows(mask, mask_width, mask_height, samples)) {
                    free(samples);
                    CVPixelBufferRelease(mask);
                    return 5;
                }
                CVPixelBufferRelease(mask);
                uint32_t x0 = mask_width;
                uint32_t y0 = mask_height;
                uint32_t x1 = 0;
                uint32_t y1 = 0;
                uint32_t nonzero = 0;
                for (uint32_t y = 0; y < mask_height; y++) {
                    for (uint32_t x = 0; x < mask_width; x++) {
                        float value = samples[(size_t)y * mask_width + x];
                        if (value <= 0.0f) {
                            samples[(size_t)y * mask_width + x] = 0.0f;
                            continue;
                        }
                        samples[(size_t)y * mask_width + x] = value > 1.0f ? 1.0f : value;
                        nonzero++;
                        if (x < x0) { x0 = x; }
                        if (x > x1) { x1 = x; }
                        if (y < y0) { y0 = y; }
                        if (y > y1) { y1 = y; }
                    }
                }
                if (nonzero == 0 || x0 > x1 || y0 > y1) {
                    free(samples);
                    return 5;
                }
                lc_vision_candidate candidate = {0};
                candidate.instance = (uint32_t)instance;
                candidate.width = mask_width;
                candidate.height = mask_height;
                candidate.x0 = x0;
                candidate.y0 = y0;
                candidate.x1 = x1 + 1;
                candidate.y1 = y1 + 1;
                candidate.coverage = (float)nonzero / (float)count;
                out[declared] = candidate;
                callback((uint32_t)instance, mask_width, mask_height, samples, ctx);
                declared++;
                free(samples);
            }
            if (declared == 0) {
                return 2; // 无前景实例
            }
            *out_count = declared;
            return 0;
        }
    }
    return 1;
}

static int32_t lc_fg_fail(int32_t code, const char *where) {
    if (getenv("LUMICRAFT_C18_SUBJECT_DEBUG") != NULL) {
        fprintf(stderr, "subject-bridge: %s -> %d\n", where, code);
    }
    return code;
}

// C18 · 通用前景实例并集。零实例是「未找到主体」，坏栅格是失败；
// 不按序号或面积挑实例，也不调用人物实例供应者。
int32_t lc_vision_foreground(const uint8_t *rgba, uint32_t width, uint32_t height,
                             lc_vision_mask_cb callback, void *ctx,
                             uint32_t *out_width, uint32_t *out_height) {
    if (out_width != NULL) { *out_width = 0; }
    if (out_height != NULL) { *out_height = 0; }
    if (rgba == NULL || width == 0 || height == 0 || callback == NULL
        || out_width == NULL || out_height == NULL) {
        return lc_fg_fail(3, "args");
    }
    if (@available(macOS 14.0, *)) {
        Class request_class = NSClassFromString(@"VNGenerateForegroundInstanceMaskRequest");
        if (request_class == Nil) {
            return lc_fg_fail(1, "class");
        }
        @autoreleasepool {
            NSError *error = nil;
            CGColorSpaceRef space = CGColorSpaceCreateDeviceRGB();
            CGContextRef context = CGBitmapContextCreate(
                (void *)rgba, width, height, 8, (size_t)width * 4, space,
                kCGBitmapByteOrder32Big | kCGImageAlphaPremultipliedLast);
            CGColorSpaceRelease(space);
            if (context == NULL) { return lc_fg_fail(3, "context"); }
            CGImageRef image = CGBitmapContextCreateImage(context);
            CGContextRelease(context);
            if (image == NULL) { return lc_fg_fail(3, "image"); }
            VNImageRequestHandler *handler =
                [[VNImageRequestHandler alloc] initWithCGImage:image options:@{}];
            CGImageRelease(image);
            VNGenerateForegroundInstanceMaskRequest *request = [[request_class alloc] init];
            if (![handler performRequests:@[ request ] error:&error]) {
                return lc_fg_fail(3, "perform");
            }
            NSArray<VNInstanceMaskObservation *> *results = request.results;
            if (results.count == 0) { return lc_fg_fail(2, "no_result"); }
            VNInstanceMaskObservation *observation = results.firstObject;
            NSIndexSet *instances = observation.allInstances;
            NSMutableIndexSet *foreground = [NSMutableIndexSet indexSet];
            for (NSUInteger instance = [instances firstIndex]; instance != NSNotFound;
                 instance = [instances indexGreaterThanIndex:instance]) {
                if (instance != 0) { [foreground addIndex:instance]; }
            }
            if (foreground.count == 0) { return 2; }
            NSError *mask_error = nil;
            CVPixelBufferRef first = [observation generateMaskForInstances:foreground
                                                                     error:&mask_error];
            uint32_t mask_width = 0;
            uint32_t mask_height = 0;
            if (!lc_valid_mask_buffer(first, &mask_width, &mask_height)) {
                if (first != NULL) { CVPixelBufferRelease(first); }
                return lc_fg_fail(5, "bad_mask");
            }
            size_t count = (size_t)mask_width * (size_t)mask_height;
            if (count == 0 || count > SIZE_MAX / sizeof(float)) {
                CVPixelBufferRelease(first);
                return lc_fg_fail(5, "alloc");
            }
            float *samples = (float *)malloc(count * sizeof(float));
            if (samples == NULL || !lc_copy_rows(first, mask_width, mask_height, samples)) {
                free(samples);
                CVPixelBufferRelease(first);
                return 5;
            }
            CVPixelBufferRelease(first);
            uint32_t nonzero = 0;
            for (size_t i = 0; i < count; i++) {
                float value = samples[i];
                if (!isfinite(value)) {
                    free(samples);
                    return 5;
                }
                if (value <= 0.0f) {
                    samples[i] = 0.0f;
                    continue;
                }
                samples[i] = value > 1.0f ? 1.0f : value;
                nonzero++;
            }
            if (nonzero == 0) {
                free(samples);
                return lc_fg_fail(5, "empty");
            }
            *out_width = mask_width;
            *out_height = mask_height;
            callback(0, mask_width, mask_height, samples, ctx);
            free(samples);
            return 0;
        }
    }
    return lc_fg_fail(1, "unavailable");
}

// V3-14 · 2.2：前景分离实例。逐前景实例分别生成蒙版并回调（实例号非 0），
// 调用方按落点命中其一；超过 max_instances 不声明。任一实例坏栅格整批失败，
// 不让部分实例冒充完整结果。与 lc_vision_foreground（并集）独立，互不影响。
int32_t lc_vision_foreground_instances(const uint8_t *rgba, uint32_t width, uint32_t height,
                                        uint32_t max_instances, lc_vision_mask_cb callback,
                                        void *ctx, uint32_t *out_count) {
    if (out_count != NULL) { *out_count = 0; }
    if (rgba == NULL || width == 0 || height == 0 || callback == NULL || out_count == NULL
        || max_instances == 0) {
        return lc_fg_fail(3, "args");
    }
    if (@available(macOS 14.0, *)) {
        Class request_class = NSClassFromString(@"VNGenerateForegroundInstanceMaskRequest");
        if (request_class == Nil) { return lc_fg_fail(1, "class"); }
        @autoreleasepool {
            NSError *error = nil;
            CGColorSpaceRef space = CGColorSpaceCreateDeviceRGB();
            CGContextRef context = CGBitmapContextCreate(
                (void *)rgba, width, height, 8, (size_t)width * 4, space,
                kCGBitmapByteOrder32Big | kCGImageAlphaPremultipliedLast);
            CGColorSpaceRelease(space);
            if (context == NULL) { return lc_fg_fail(3, "context"); }
            CGImageRef image = CGBitmapContextCreateImage(context);
            CGContextRelease(context);
            if (image == NULL) { return lc_fg_fail(3, "image"); }
            VNImageRequestHandler *handler =
                [[VNImageRequestHandler alloc] initWithCGImage:image options:@{}];
            CGImageRelease(image);
            VNGenerateForegroundInstanceMaskRequest *request = [[request_class alloc] init];
            if (![handler performRequests:@[ request ] error:&error]) {
                return lc_fg_fail(3, "perform");
            }
            NSArray<VNInstanceMaskObservation *> *results = request.results;
            if (results.count == 0) { return lc_fg_fail(2, "no_result"); }
            VNInstanceMaskObservation *observation = results.firstObject;
            NSIndexSet *instances = observation.allInstances;
            uint32_t declared = 0;
            for (NSUInteger instance = [instances firstIndex]; instance != NSNotFound;
                 instance = [instances indexGreaterThanIndex:instance]) {
                if (instance == 0) { continue; }
                if (declared >= max_instances) { break; }
                NSError *mask_error = nil;
                CVPixelBufferRef mask = [observation generateMaskForInstances:
                    [NSIndexSet indexSetWithIndex:instance] error:&mask_error];
                uint32_t mask_width = 0;
                uint32_t mask_height = 0;
                if (!lc_valid_mask_buffer(mask, &mask_width, &mask_height)) {
                    if (mask != NULL) { CVPixelBufferRelease(mask); }
                    return lc_fg_fail(5, "bad_mask");
                }
                size_t count = (size_t)mask_width * (size_t)mask_height;
                if (count == 0 || count > SIZE_MAX / sizeof(float)) {
                    CVPixelBufferRelease(mask);
                    return lc_fg_fail(5, "alloc");
                }
                float *samples = (float *)malloc(count * sizeof(float));
                if (samples == NULL || !lc_copy_rows(mask, mask_width, mask_height, samples)) {
                    free(samples);
                    CVPixelBufferRelease(mask);
                    return 5;
                }
                CVPixelBufferRelease(mask);
                uint32_t nonzero = 0;
                for (size_t i = 0; i < count; i++) {
                    float value = samples[i];
                    if (!isfinite(value)) { free(samples); return 5; }
                    if (value <= 0.0f) { samples[i] = 0.0f; continue; }
                    samples[i] = value > 1.0f ? 1.0f : value;
                    nonzero++;
                }
                if (nonzero == 0) { free(samples); return lc_fg_fail(5, "empty"); }
                callback((uint32_t)instance, mask_width, mask_height, samples, ctx);
                declared++;
                free(samples);
            }
            if (declared == 0) { return lc_fg_fail(2, "no_result"); }
            *out_count = declared;
            return 0;
        }
    }
    return lc_fg_fail(1, "unavailable");
}

// C18 · 通用前景能力的轻量探针，不构造请求也不分配蒙版。
int32_t lc_foreground_capabilities(char *version_out, size_t cap, uint32_t *revision) {
    if (revision != NULL) { *revision = 0; }
    if (@available(macOS 14.0, *)) {
        Class request_class = NSClassFromString(@"VNGenerateForegroundInstanceMaskRequest");
        if (request_class == Nil) {
            return 1;
        }
        if (revision != NULL) { *revision = 1; }
        lc_vision_write_version(version_out, cap, "vision.foreground.rev1");
        return 0;
    }
    lc_vision_write_version(version_out, cap, "vision.unsupported-os");
    return 1;
}

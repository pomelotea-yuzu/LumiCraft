// C21 · 随包深度 Core ML 适配。只接收方向已校正、等比缩放并铺好中灰的
// SDR RGBA 代理（固定 518×392），只向调用方交付固定 518×392 的单通道
// 浮点相对逆深度；P02/P98 归一、有效域、焦点与引导亮度都在 Rust 侧版本化。
// 只从主包读取已编译模型，不查开发机路径、不联网。

#import <Foundation/Foundation.h>
#import <CoreGraphics/CoreGraphics.h>
#import <CoreML/CoreML.h>
#import <CoreVideo/CoreVideo.h>

#include <math.h>
#include <stdio.h>
#include <stdint.h>
#include <string.h>

typedef void (*lc_depth_cb)(uint32_t width, uint32_t height,
                            const float *depth, void *ctx);

static const uint32_t LC_DEPTH_W = 518;
static const uint32_t LC_DEPTH_H = 392;

static float lc_half_to_float(uint16_t h) {
    uint32_t sign = (uint32_t)(h & 0x8000u) << 16;
    uint32_t exponent = (h >> 10) & 0x1fu;
    uint32_t mantissa = h & 0x03ffu;
    if (exponent == 0) {
        if (mantissa == 0) {
            union { uint32_t u; float f; } out = { sign };
            return out.f;
        }
        while ((mantissa & 0x0400u) == 0) {
            mantissa <<= 1;
            exponent--;
        }
        mantissa &= 0x03ffu;
        exponent++;
    }
    if (exponent == 31) {
        union { uint32_t u; float f; } out = { sign | 0x7f800000u | (mantissa << 13) };
        return out.f;
    }
    uint32_t bits = sign | ((exponent + 112u) << 23) | (mantissa << 13);
    union { uint32_t u; float f; } out = { bits };
    return out.f;
}

static NSURL *lc_depth_model_url(void) {
    NSBundle *bundle = [NSBundle mainBundle];
    NSURL *url = [bundle URLForResource:@"DepthSmall" withExtension:@"mlmodelc"];
    if (url == NULL) {
        NSURL *nested = [[bundle resourceURL] URLByAppendingPathComponent:@"resources/DepthSmall.mlmodelc"];
        if (nested != NULL && [[NSFileManager defaultManager] fileExistsAtPath:[nested path]]) {
            url = nested;
        }
    }
    if (url == NULL && [bundle bundleIdentifier] == NULL) {
        NSURL *near = [[[bundle executableURL] URLByDeletingLastPathComponent]
            URLByAppendingPathComponent:@"resources/DepthSmall.mlmodelc"];
        if (near != nil && [[NSFileManager defaultManager] fileExistsAtPath:[near path]]) {
            url = near;
        }
    }
    if (url == NULL && [bundle bundleIdentifier] == NULL) {
        // 独立探针与测试宿主没有主包标识：只认显式注入的已编译资源路径。
        NSString *path = [[NSProcessInfo processInfo].environment objectForKey:@"LUMICRAFT_C21_DEPTH_MODEL"];
        if (path != nil) {
            return [NSURL fileURLWithPath:path];
        }
    }
    return url;
}

int32_t lc_depth_probe(void) {
    @autoreleasepool {
        NSURL *url = lc_depth_model_url();
        if (url == nil) return 1;
        MLModel *model = [MLModel modelWithContentsOfURL:url error:nil];
        MLImageConstraint *input = model.modelDescription.inputDescriptionsByName[@"image"].imageConstraint;
        MLImageConstraint *output = model.modelDescription.outputDescriptionsByName[@"depth"].imageConstraint;
        return input != nil && output != nil && input.pixelsWide == LC_DEPTH_W
            && input.pixelsHigh == LC_DEPTH_H && output.pixelsWide == LC_DEPTH_W
            && output.pixelsHigh == LC_DEPTH_H
            && output.pixelFormatType == kCVPixelFormatType_OneComponent16Half ? 0 : 2;
    }
}

int32_t lc_depth_capabilities(char *version_out, size_t cap) {
    if (version_out != NULL && cap > 0) {
        const char *tag = "dadiv2s.f16.518x392.r1";
        size_t len = strlen(tag);
        if (len >= cap) { len = cap - 1; }
        memcpy(version_out, tag, len);
        version_out[len] = '\0';
    }
    return lc_depth_model_url() == NULL ? 1 : 0;
}

static CVPixelBufferRef lc_depth_input_buffer(const uint8_t *rgba) {
    // 32ARGB，像素已由调用方缩放/铺边到 LC_DEPTH_W×LC_DEPTH_H，字节为 RGBA 顺序。
    CVPixelBufferRef buffer = NULL;
    NSDictionary *attrs = @{
        (__bridge id)kCVPixelBufferCGImageCompatibilityKey: @YES,
        (__bridge id)kCVPixelBufferCGBitmapContextCompatibilityKey: @YES,
    };
    CVReturn status = CVPixelBufferCreate(kCFAllocatorDefault, LC_DEPTH_W, LC_DEPTH_H,
                                          kCVPixelFormatType_32ARGB,
                                          (__bridge CFDictionaryRef)attrs, &buffer);
    if (status != kCVReturnSuccess) { return NULL; }
    CVPixelBufferLockBaseAddress(buffer, 0);
    uint8_t *base = (uint8_t *)CVPixelBufferGetBaseAddress(buffer);
    size_t stride = CVPixelBufferGetBytesPerRow(buffer);
    BOOL ok = base != NULL && stride >= (size_t)LC_DEPTH_W * 4;
    if (ok) {
        for (uint32_t y = 0; y < LC_DEPTH_H && ok; y++) {
            for (uint32_t x = 0; x < LC_DEPTH_W; x++) {
                size_t src = ((size_t)y * LC_DEPTH_W + x) * 4;
                size_t dst = (size_t)y * stride + (size_t)x * 4;
                // RGBA -> ARGB（Alpha 忽略，填 255）
                base[dst + 0] = 255;
                base[dst + 1] = rgba[src + 0];
                base[dst + 2] = rgba[src + 1];
                base[dst + 3] = rgba[src + 2];
            }
        }
    }
    CVPixelBufferUnlockBaseAddress(buffer, 0);
    if (!ok) {
        CVPixelBufferRelease(buffer);
        return NULL;
    }
    return buffer;
}

static int32_t lc_depth_fail(int32_t code, const char *where) {
    if (getenv("LUMICRAFT_C21_DEPTH_DEBUG") != NULL) {
        fprintf(stderr, "depth-bridge: %s -> %d\n", where, code);
    }
    return code;
}

int32_t lc_depth_estimate(const uint8_t *rgba, uint32_t width, uint32_t height,
                          lc_depth_cb callback, void *ctx) {
    if (callback == NULL || rgba == NULL || width != LC_DEPTH_W || height != LC_DEPTH_H) {
        return lc_depth_fail(3, "args");
    }
    NSURL *url = lc_depth_model_url();
    if (url == NULL) { return lc_depth_fail(1, "resource"); }
    NSError *error = nil;
    MLModel *model = [MLModel modelWithContentsOfURL:url error:&error];
    if (model == NULL) { return lc_depth_fail(1, "model"); }
    CVPixelBufferRef input = lc_depth_input_buffer(rgba);
    if (input == NULL) { return lc_depth_fail(3, "input-buffer"); }
    MLDictionaryFeatureProvider *features =
        [[MLDictionaryFeatureProvider alloc] initWithDictionary:@{
            @"image": [MLFeatureValue featureValueWithPixelBuffer:input]
        } error:&error];
    CVPixelBufferRelease(input);
    if (features == NULL) { return lc_depth_fail(3, "features"); }
    id<MLFeatureProvider> output = [model predictionFromFeatures:features error:&error];
    if (output == NULL) { return lc_depth_fail(3, "prediction"); }
    MLFeatureValue *value = [output featureValueForName:@"depth"];
    CVPixelBufferRef depth = value.imageBufferValue;
    if (depth == NULL || CVPixelBufferGetWidth(depth) != LC_DEPTH_W
        || CVPixelBufferGetHeight(depth) != LC_DEPTH_H
        || CVPixelBufferGetPixelFormatType(depth) != kCVPixelFormatType_OneComponent16Half) {
        return lc_depth_fail(5, "output-shape");
    }
    size_t count = (size_t)LC_DEPTH_W * LC_DEPTH_H;
    float *samples = (float *)malloc(count * sizeof(float));
    if (samples == NULL) { return lc_depth_fail(3, "alloc"); }
    if (CVPixelBufferLockBaseAddress(depth, kCVPixelBufferLock_ReadOnly) != kCVReturnSuccess) {
        free(samples);
        return lc_depth_fail(5, "lock");
    }
    const uint8_t *base = (const uint8_t *)CVPixelBufferGetBaseAddress(depth);
    size_t stride = CVPixelBufferGetBytesPerRow(depth);
    BOOL valid = base != NULL && stride >= LC_DEPTH_W * 2;
    if (valid) {
        for (uint32_t y = 0; y < LC_DEPTH_H; y++) {
            for (uint32_t x = 0; x < LC_DEPTH_W; x++) {
                uint16_t word;
                memcpy(&word, base + (size_t)y * stride + (size_t)x * 2, 2);
                float v = lc_half_to_float(word);
                if (!isfinite(v)) { valid = NO; break; }
                samples[(size_t)y * LC_DEPTH_W + x] = v;
            }
            if (!valid) { break; }
        }
    }
    CVPixelBufferUnlockBaseAddress(depth, kCVPixelBufferLock_ReadOnly);
    if (!valid) {
        free(samples);
        return lc_depth_fail(5, "samples");
    }
    callback(LC_DEPTH_W, LC_DEPTH_H, samples, ctx);
    free(samples);
    return 0;
}

// C18 · 随包天空 Core ML 适配。只接收方向已校正的 SDR RGBA 代理，
// 只向调用方交付固定 384×384 的单通道原始概率；阈值与置信面积在 Rust 侧版本化。
// 只从主包读取已编译模型，不查开发机路径、不联网。

#import <Foundation/Foundation.h>
#import <CoreGraphics/CoreGraphics.h>
#import <CoreML/CoreML.h>
#import <CoreVideo/CoreVideo.h>

#include <math.h>
#include <stdio.h>
#include <stdint.h>
#include <string.h>

typedef void (*lc_sky_mask_cb)(uint32_t instance, uint32_t width, uint32_t height,
                               const float *samples, void *ctx);

static const uint32_t LC_SKY_EDGE = 384;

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

static NSURL *lc_sky_model_url(void) {
    NSBundle *bundle = [NSBundle mainBundle];
    NSURL *url = [bundle URLForResource:@"SkySegSmall" withExtension:@"mlmodelc"];
    if (url == NULL) {
        NSURL *nested = [[bundle resourceURL] URLByAppendingPathComponent:@"resources/SkySegSmall.mlmodelc"];
        if (nested != NULL && [[NSFileManager defaultManager] fileExistsAtPath:[nested path]]) {
            url = nested;
        }
    }
    if (url == NULL && [bundle bundleIdentifier] == NULL) {
        NSString *path = [[NSProcessInfo processInfo].environment objectForKey:@"LUMICRAFT_C18_SKY_MODEL"];
        if (path != nil) return [NSURL fileURLWithPath:path];
        NSURL *near = [[[bundle executableURL] URLByDeletingLastPathComponent]
            URLByAppendingPathComponent:@"resources/SkySegSmall.mlmodelc"];
        if (near != nil && [[NSFileManager defaultManager] fileExistsAtPath:[near path]]) {
            url = near;
        }
    }
    return url;
}

int32_t lc_sky_capabilities(char *version_out, size_t cap) {
    if (version_out != NULL && cap > 0) {
        const char *tag = "skyseg.u2netp.coreml.384.rev1";
        size_t len = strlen(tag);
        if (len >= cap) { len = cap - 1; }
        memcpy(version_out, tag, len);
        version_out[len] = '\0';
    }
    return lc_sky_model_url() == NULL ? 1 : 0;
}

static CVPixelBufferRef lc_sky_rgba_buffer(const uint8_t *rgba, uint32_t width, uint32_t height) {
    CGColorSpaceRef space = CGColorSpaceCreateDeviceRGB();
    CGContextRef context = CGBitmapContextCreate(
        (void *)rgba, width, height, 8, (size_t)width * 4, space,
        kCGBitmapByteOrder32Big | kCGImageAlphaPremultipliedLast);
    CGColorSpaceRelease(space);
    if (context == NULL) { return NULL; }
    CGImageRef image = CGBitmapContextCreateImage(context);
    CGContextRelease(context);
    if (image == NULL) { return NULL; }

    CVPixelBufferRef buffer = NULL;
    NSDictionary *attrs = @{
        (__bridge id)kCVPixelBufferCGImageCompatibilityKey: @YES,
        (__bridge id)kCVPixelBufferCGBitmapContextCompatibilityKey: @YES,
    };
    CVReturn status = CVPixelBufferCreate(kCFAllocatorDefault, LC_SKY_EDGE, LC_SKY_EDGE,
                                          kCVPixelFormatType_32ARGB,
                                          (__bridge CFDictionaryRef)attrs, &buffer);
    if (status != kCVReturnSuccess) {
        CGImageRelease(image);
        return NULL;
    }
    CVPixelBufferLockBaseAddress(buffer, 0);
    CGContextRef target = CGBitmapContextCreate(
        CVPixelBufferGetBaseAddress(buffer), LC_SKY_EDGE, LC_SKY_EDGE, 8,
        CVPixelBufferGetBytesPerRow(buffer), CGColorSpaceCreateDeviceRGB(),
        kCGBitmapByteOrder32Big | kCGImageAlphaNoneSkipFirst);
    if (target == NULL) {
        CVPixelBufferUnlockBaseAddress(buffer, 0);
        CVPixelBufferRelease(buffer);
        CGImageRelease(image);
        return NULL;
    }
    CGContextDrawImage(target, CGRectMake(0, 0, LC_SKY_EDGE, LC_SKY_EDGE), image);
    CGContextRelease(target);
    CVPixelBufferUnlockBaseAddress(buffer, 0);
    CGImageRelease(image);
    return buffer;
}

static int32_t lc_sky_fail(int32_t code, const char *where) {
    if (getenv("LUMICRAFT_C18_SKY_DEBUG") != NULL) {
        fprintf(stderr, "sky-bridge: %s -> %d\n", where, code);
    }
    return code;
}

static NSURL *lc_sky_file_url(const char *path) {
    if (path == NULL) return lc_sky_model_url();
    return [NSURL fileURLWithFileSystemRepresentation:path isDirectory:YES relativeToURL:nil];
}

static BOOL lc_sky_shape(MLModel *model) {
    MLImageConstraint *input = model.modelDescription.inputDescriptionsByName[@"image"].imageConstraint;
    MLImageConstraint *output = model.modelDescription.outputDescriptionsByName[@"sky"].imageConstraint;
    return input != nil && output != nil && input.pixelsWide == LC_SKY_EDGE
        && input.pixelsHigh == LC_SKY_EDGE && output.pixelsWide == LC_SKY_EDGE
        && output.pixelsHigh == LC_SKY_EDGE
        && output.pixelFormatType == kCVPixelFormatType_OneComponent16Half;
}

int32_t lc_sky_probe(const char *path) {
    @autoreleasepool {
        NSURL *url = lc_sky_file_url(path);
        if (url == nil) return 1;
        return lc_sky_shape([MLModel modelWithContentsOfURL:url error:nil]) ? 0 : 2;
    }
}

int32_t lc_sky_segment(const char *path, const uint8_t *rgba, uint32_t width, uint32_t height,
                       lc_sky_mask_cb callback, void *ctx) {
    if (callback == NULL || rgba == NULL || width == 0 || height == 0) { return lc_sky_fail(3, "args"); }
    NSURL *url = lc_sky_file_url(path);
    if (url == NULL) { return lc_sky_fail(1, "resource"); }
    NSError *error = nil;
    MLModel *model = [MLModel modelWithContentsOfURL:url error:&error];
    if (!lc_sky_shape(model)) { return lc_sky_fail(1, "model"); }
    CVPixelBufferRef input = lc_sky_rgba_buffer(rgba, width, height);
    if (input == NULL) { return lc_sky_fail(3, "input-buffer"); }
    MLDictionaryFeatureProvider *features =
        [[MLDictionaryFeatureProvider alloc] initWithDictionary:@{
            @"image": [MLFeatureValue featureValueWithPixelBuffer:input]
        } error:&error];
    CVPixelBufferRelease(input);
    if (features == NULL) { return lc_sky_fail(3, "features"); }
    id<MLFeatureProvider> output = [model predictionFromFeatures:features error:&error];
    if (output == NULL) { return lc_sky_fail(3, "prediction"); }
    MLFeatureValue *value = [output featureValueForName:@"sky"];
    CVPixelBufferRef mask = value.imageBufferValue;
    if (mask == NULL || CVPixelBufferGetWidth(mask) != LC_SKY_EDGE
        || CVPixelBufferGetHeight(mask) != LC_SKY_EDGE
        || CVPixelBufferGetPixelFormatType(mask) != kCVPixelFormatType_OneComponent16Half) {
        return lc_sky_fail(5, "output-shape");
    }
    size_t count = (size_t)LC_SKY_EDGE * LC_SKY_EDGE;
    float *samples = (float *)malloc(count * sizeof(float));
    if (samples == NULL) { return lc_sky_fail(3, "alloc"); }
    if (CVPixelBufferLockBaseAddress(mask, kCVPixelBufferLock_ReadOnly) != kCVReturnSuccess) {
        free(samples);
        return lc_sky_fail(5, "lock");
    }
    const uint8_t *base = (const uint8_t *)CVPixelBufferGetBaseAddress(mask);
    size_t stride = CVPixelBufferGetBytesPerRow(mask);
    BOOL valid = base != NULL && stride >= LC_SKY_EDGE * 2;
    if (valid) {
        for (uint32_t y = 0; y < LC_SKY_EDGE; y++) {
            for (uint32_t x = 0; x < LC_SKY_EDGE; x++) {
                uint16_t word;
                memcpy(&word, base + (size_t)y * stride + (size_t)x * 2, 2);
                float v = lc_half_to_float(word);
                if (!isfinite(v)) { valid = NO; break; }
                samples[(size_t)y * LC_SKY_EDGE + x] = fminf(fmaxf(v, 0.0f), 1.0f);
            }
            if (!valid) { break; }
        }
    }
    CVPixelBufferUnlockBaseAddress(mask, kCVPixelBufferLock_ReadOnly);
    if (!valid) {
        free(samples);
        return lc_sky_fail(5, "samples");
    }
    callback(0, LC_SKY_EDGE, LC_SKY_EDGE, samples, ctx);
    free(samples);
    return 0;
}

static void lc_sky_smoke_result(uint32_t instance, uint32_t width, uint32_t height,
                                const float *samples, void *context) {
    (void)instance;
    (void)width;
    (void)height;
    (void)samples;
    (void)context;
}

int32_t lc_sky_install_model(const char *package_path, const char *output_path) {
    @autoreleasepool {
        NSError *error = nil;
        NSURL *package = lc_sky_file_url(package_path);
        NSURL *output = lc_sky_file_url(output_path);
        NSURL *compiled = [MLModel compileModelAtURL:package error:&error];
        if (compiled == nil) return lc_sky_fail(1, "compile");
        NSFileManager *files = [NSFileManager defaultManager];
        BOOL copied = [files copyItemAtURL:compiled toURL:output error:&error];
        [files removeItemAtURL:compiled error:nil];
        if (!copied) return lc_sky_fail(2, "copy-compiled");
        const uint8_t pixels[] = { 116, 164, 206, 255, 130, 140, 110, 255,
                                   70,  84,  65, 255,  46,  62,  35, 255 };
        return lc_sky_segment(output_path, pixels, 2, 2, lc_sky_smoke_result, NULL);
    }
}

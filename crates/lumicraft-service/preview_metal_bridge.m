// V4-5.5/2.1 · 预览 GPU 资源桥接：常驻 Metal 设备/队列/纹理 + Core Image→Metal 纹理 RAW 显影。
//
// 与既有 CPU 路径同一份显影参数语义（曝光、中性色温/色调目标、scaleFactor、区域裁剪、方向、
// 基础显影旋钮）；CIRAWFilter 与 CIContext 绑定同一 MTLQueue，输出 rgba32Float 纹理
// （注意：相对位图行序上下翻转，调用方按 flipY 取样）。另有 f32 纹理上传/按区域回读与
// 线性→sRGB8 显示转换核（字节规则与 lumicraft-io::to_srgb8 相同，用于核对显示结果）。

#import <CoreGraphics/CoreGraphics.h>
#import <CoreImage/CoreImage.h>
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#import <objc/runtime.h>

#include <stdint.h>
#include <string.h>

enum {
    LC_PM_OK = 0,
    LC_PM_NO_DEVICE = 1,
    LC_PM_BAD_ARG = 2,
    LC_PM_RAW_FAIL = 3,
    LC_PM_RENDER_FAIL = 4,
    LC_PM_TEXTURE_FAIL = 5,
    LC_PM_PIPELINE_FAIL = 6,
};

@interface LCPreviewSession : NSObject
@property (nonatomic, strong) id<MTLDevice> device;
@property (nonatomic, strong) id<MTLCommandQueue> queue;
@property (nonatomic, strong) CIContext *ciContext;
@end
@implementation LCPreviewSession
@end

@interface LCRawFilterBox : NSObject
@property (nonatomic, strong) CIRAWFilter *filter;
@property (nonatomic, assign) CGSize nativeSize;
@property (nonatomic, copy) NSString *decoderVersion;
@end
@implementation LCRawFilterBox
@end

@interface LCPreviewTextureBox : NSObject
@property (nonatomic, strong) id<MTLTexture> texture;
@property (nonatomic, assign) uint32_t width;
@property (nonatomic, assign) uint32_t height;
@property (nonatomic, assign) BOOL isFloat;
@end
@implementation LCPreviewTextureBox
@end

typedef struct {
    float exposure;
    float neutral_temperature;
    float neutral_tint;
    float scale;
    uint32_t region_x;
    uint32_t region_y;
    uint32_t region_w;
    uint32_t region_h; // w/h 为 0 表示整幅
    uint32_t orientation; // EXIF 1..8；0 表示不改
    uint32_t highlight_recovery; // 0/1，仅支持时写
    float luminance_denoise; // 0..1（已按 RAW_STRENGTH_MAX 归一）
    float color_denoise;
    float sharpness;
    uint32_t lens_correction; // 0/1
    uint32_t has_develop; // 0 时不写基础显影旋钮（保持解码器默认，与 CPU 旧路径一致）
} LCRawDevelopParams;

static const char *kDisplayKernelSource =
    "#include <metal_stdlib>\n"
    "using namespace metal;\n"
    "static inline float srgb_inverse(float y) {\n"
    "  y = clamp(y, 0.0f, 1.0f);\n"
    "  return (y <= 0.0031308f) ? (y * 12.92f) : (1.055f * powr(y, 1.0f / 2.4f) - 0.055f);\n"
    "}\n"
    "static inline uchar encode_u8(float linear) {\n"
    "  float s = srgb_inverse(linear);\n"
    "  float v = floor(clamp(s * 255.0f + 0.5f, 0.0f, 255.0f));\n"
    "  return uchar(v);\n"
    "}\n"
    "kernel void lc_preview_display(texture2d<float, access::read> src [[texture(0)]],\n"
    "                               device uchar *out [[buffer(0)]],\n"
    "                               uint2 gid [[thread_position_in_grid]]) {\n"
    "  uint w = src.get_width();\n"
    "  uint h = src.get_height();\n"
    "  if (gid.x >= w || gid.y >= h) return;\n"
    "  float4 p = src.read(gid);\n"
    "  float a = clamp(p.a, 0.0f, 1.0f);\n"
    "  size_t idx = ((size_t)gid.y * w + gid.x) * 4;\n"
    "  if (a == 0.0f) {\n"
    "    out[idx] = 0; out[idx + 1] = 0; out[idx + 2] = 0; out[idx + 3] = 0;\n"
    "    return;\n"
    "  }\n"
    "  out[idx] = encode_u8(p.r);\n"
    "  out[idx + 1] = encode_u8(p.g);\n"
    "  out[idx + 2] = encode_u8(p.b);\n"
    "  out[idx + 3] = uchar(floor(clamp(a * 255.0f + 0.5f, 0.0f, 255.0f)));\n"
    "}\n";

static id<MTLComputePipelineState> LCGetDisplayPipeline(LCPreviewSession *session) {
    static void *assocKey = &assocKey;
    id<MTLComputePipelineState> pipe = objc_getAssociatedObject(session, assocKey);
    if (pipe != nil) return pipe;
    NSError *err = nil;
    NSString *src = [NSString stringWithUTF8String:kDisplayKernelSource];
    id<MTLLibrary> lib = [session.device newLibraryWithSource:src options:nil error:&err];
    if (lib == nil) return nil;
    id<MTLFunction> fn = [lib newFunctionWithName:@"lc_preview_display"];
    if (fn == nil) return nil;
    pipe = [session.device newComputePipelineStateWithFunction:fn error:&err];
    if (pipe != nil) objc_setAssociatedObject(session, assocKey, pipe, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    return pipe;
}

void *lc_preview_create(uint32_t *status) {
    @autoreleasepool {
        id<MTLDevice> device = MTLCreateSystemDefaultDevice();
        if (device == nil) {
            if (status != NULL) *status = LC_PM_NO_DEVICE;
            return NULL;
        }
        id<MTLCommandQueue> queue = [device newCommandQueue];
        if (queue == nil) {
            if (status != NULL) *status = LC_PM_NO_DEVICE;
            return NULL;
        }
        NSDictionary *options = @{ kCIContextWorkingColorSpace: [NSNull null] };
        CIContext *ci = [CIContext contextWithMTLCommandQueue:queue options:options];
        if (ci == nil) {
            if (status != NULL) *status = LC_PM_NO_DEVICE;
            return NULL;
        }
        LCPreviewSession *session = [[LCPreviewSession alloc] init];
        session.device = device;
        session.queue = queue;
        session.ciContext = ci;
        if (status != NULL) *status = LC_PM_OK;
        return (__bridge_retained void *)session;
    }
}

void lc_preview_destroy(void *handle) {
    if (handle == NULL) return;
    (void)(__bridge_transfer LCPreviewSession *)handle;
}

/// 建 RAW 滤镜（按内容字节 + UTI）；核对 decoderVersion 非空（防静默回退内嵌预览）。
void *lc_raw_filter_create(const uint8_t *bytes, size_t len, const char *uti, uint32_t *status) {
    if (bytes == NULL || len == 0 || uti == NULL) {
        if (status != NULL) *status = LC_PM_BAD_ARG;
        return NULL;
    }
    @autoreleasepool {
        NSData *data = [NSData dataWithBytes:bytes length:len];
        NSString *hint = [NSString stringWithUTF8String:uti];
        CIRAWFilter *filter = [CIRAWFilter filterWithImageData:data identifierHint:hint];
        if (filter == nil) {
            if (status != NULL) *status = LC_PM_RAW_FAIL;
            return NULL;
        }
        NSString *version = filter.decoderVersion;
        if (version == nil || version.length == 0) {
            if (status != NULL) *status = LC_PM_RAW_FAIL;
            return NULL;
        }
        LCRawFilterBox *box = [[LCRawFilterBox alloc] init];
        box.filter = filter;
        box.nativeSize = filter.nativeSize;
        box.decoderVersion = version;
        if (status != NULL) *status = LC_PM_OK;
        return (__bridge_retained void *)box;
    }
}

void lc_raw_filter_destroy(void *handle) {
    if (handle == NULL) return;
    (void)(__bridge_transfer LCRawFilterBox *)handle;
}

float lc_raw_filter_native_temperature(void *handle) {
    if (handle == NULL) return 0.0f;
    LCRawFilterBox *box = (__bridge LCRawFilterBox *)handle;
    return box.filter.neutralTemperature;
}

float lc_raw_filter_native_tint(void *handle) {
    if (handle == NULL) return 0.0f;
    LCRawFilterBox *box = (__bridge LCRawFilterBox *)handle;
    return box.filter.neutralTint;
}

void lc_raw_filter_native_size(void *handle, uint32_t *w, uint32_t *h) {
    if (handle == NULL) return;
    LCRawFilterBox *box = (__bridge LCRawFilterBox *)handle;
    if (w != NULL) *w = (uint32_t)lround(box.nativeSize.width);
    if (h != NULL) *h = (uint32_t)lround(box.nativeSize.height);
}

/// 显影（整幅/缩放/区域）到新的 rgba32Float 共享纹理；调用线程同步等待完成。
/// 输出纹理行序为 Core Image/Metal 约定（相对位图上下翻转）。
void *lc_raw_develop_texture(void *session_handle, void *raw_handle, const LCRawDevelopParams *params,
                             uint32_t *out_w, uint32_t *out_h, uint32_t *status) {
    if (session_handle == NULL || raw_handle == NULL || params == NULL) {
        if (status != NULL) *status = LC_PM_BAD_ARG;
        return NULL;
    }
    @autoreleasepool {
        LCPreviewSession *session = (__bridge LCPreviewSession *)session_handle;
        LCRawFilterBox *box = (__bridge LCRawFilterBox *)raw_handle;
        CIRAWFilter *filter = box.filter;
        filter.exposure = params->exposure;
        filter.neutralTemperature = params->neutral_temperature;
        filter.neutralTint = params->neutral_tint;
        filter.scaleFactor = params->scale;
        if (params->orientation >= 1 && params->orientation <= 8) {
            filter.orientation = (CGImagePropertyOrientation)params->orientation;
        }
        if (params->has_develop != 0) {
            if (@available(macOS 26.0, *)) {
                if (filter.isHighlightRecoverySupported) {
                    filter.highlightRecoveryEnabled = params->highlight_recovery != 0;
                }
            }
            if (filter.isLuminanceNoiseReductionSupported) {
                filter.luminanceNoiseReductionAmount = params->luminance_denoise;
            }
            if (filter.isColorNoiseReductionSupported) {
                filter.colorNoiseReductionAmount = params->color_denoise;
            }
            if (filter.isSharpnessSupported) {
                filter.sharpnessAmount = params->sharpness;
            }
            if (filter.isLensCorrectionSupported) {
                filter.lensCorrectionEnabled = params->lens_correction != 0;
            }
        }
        CIImage *output = filter.outputImage;
        if (output == nil) {
            if (status != NULL) *status = LC_PM_RAW_FAIL;
            return NULL;
        }
        CGRect extent = output.extent;
        uint32_t fullW = (uint32_t)lround(extent.size.width);
        uint32_t fullH = (uint32_t)lround(extent.size.height);
        if (fullW == 0 || fullH == 0) {
            if (status != NULL) *status = LC_PM_RAW_FAIL;
            return NULL;
        }
        CIImage *target = output;
        CGRect bounds = CGRectMake(0, 0, fullW, fullH);
        uint32_t outW = fullW;
        uint32_t outH = fullH;
        if (params->region_w > 0 && params->region_h > 0) {
            uint32_t rx = params->region_x;
            uint32_t ry = params->region_y;
            uint32_t rw = params->region_w;
            uint32_t rh = params->region_h;
            if ((uint64_t)rx + rw > fullW || (uint64_t)ry + rh > fullH) {
                if (status != NULL) *status = LC_PM_BAD_ARG;
                return NULL;
            }
            // 区域按方向校正后的左上原点；CI 坐标原点在左下。
            CGRect crop = CGRectMake((CGFloat)rx, (CGFloat)(fullH - ry - rh), (CGFloat)rw, (CGFloat)rh);
            target = [output imageByCroppingToRect:crop];
            bounds = crop;
            outW = rw;
            outH = rh;
        }
        MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA32Float
                                                                                      width:outW height:outH mipmapped:NO];
        td.usage = MTLTextureUsageShaderRead | MTLTextureUsageShaderWrite;
        td.storageMode = MTLStorageModeShared;
        id<MTLTexture> tex = [session.device newTextureWithDescriptor:td];
        if (tex == nil) {
            if (status != NULL) *status = LC_PM_TEXTURE_FAIL;
            return NULL;
        }
        CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceExtendedLinearSRGB);
        id<MTLCommandBuffer> cb = [session.queue commandBuffer];
        if (cb == nil) {
            if (space != NULL) CGColorSpaceRelease(space);
            if (status != NULL) *status = LC_PM_RENDER_FAIL;
            return NULL;
        }
        [session.ciContext render:target toMTLTexture:tex commandBuffer:cb bounds:bounds colorSpace:space];
        [cb commit];
        [cb waitUntilCompleted];
        if (space != NULL) CGColorSpaceRelease(space);
        if (cb.status != MTLCommandBufferStatusCompleted) {
            if (status != NULL) *status = LC_PM_RENDER_FAIL;
            return NULL;
        }
        LCPreviewTextureBox *boxOut = [[LCPreviewTextureBox alloc] init];
        boxOut.texture = tex;
        boxOut.width = outW;
        boxOut.height = outH;
        boxOut.isFloat = YES;
        if (out_w != NULL) *out_w = outW;
        if (out_h != NULL) *out_h = outH;
        if (status != NULL) *status = LC_PM_OK;
        return (__bridge_retained void *)boxOut;
    }
}

/// 上传 CPU 线性 f32 RGBA（按行跨距）为常驻 rgba32Float 纹理。
void *lc_preview_texture_upload_f32(void *session_handle, const float *data, uint32_t width, uint32_t height,
                                    uint32_t stride_samples, uint32_t *status) {
    if (session_handle == NULL || data == NULL || width == 0 || height == 0 || stride_samples < width * 4) {
        if (status != NULL) *status = LC_PM_BAD_ARG;
        return NULL;
    }
    @autoreleasepool {
        LCPreviewSession *session = (__bridge LCPreviewSession *)session_handle;
        MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA32Float
                                                                                      width:width height:height mipmapped:NO];
        td.usage = MTLTextureUsageShaderRead | MTLTextureUsageShaderWrite;
        td.storageMode = MTLStorageModeShared;
        id<MTLTexture> tex = [session.device newTextureWithDescriptor:td];
        if (tex == nil) {
            if (status != NULL) *status = LC_PM_TEXTURE_FAIL;
            return NULL;
        }
        const size_t rowSamples = (size_t)width * 4;
        if ((size_t)stride_samples == rowSamples) {
            [tex replaceRegion:MTLRegionMake2D(0, 0, width, height) mipmapLevel:0
                     withBytes:data bytesPerRow:rowSamples * sizeof(float)];
        } else {
            float *packed = (float *)malloc(rowSamples * height * sizeof(float));
            if (packed == NULL) {
                if (status != NULL) *status = LC_PM_TEXTURE_FAIL;
                return NULL;
            }
            for (uint32_t y = 0; y < height; ++y) {
                memcpy(packed + (size_t)y * rowSamples, data + (size_t)y * stride_samples, rowSamples * sizeof(float));
            }
            [tex replaceRegion:MTLRegionMake2D(0, 0, width, height) mipmapLevel:0
                     withBytes:packed bytesPerRow:rowSamples * sizeof(float)];
            free(packed);
        }
        LCPreviewTextureBox *box = [[LCPreviewTextureBox alloc] init];
        box.texture = tex;
        box.width = width;
        box.height = height;
        box.isFloat = YES;
        if (status != NULL) *status = LC_PM_OK;
        return (__bridge_retained void *)box;
    }
}

void lc_preview_texture_destroy(void *tex_handle) {
    if (tex_handle == NULL) return;
    (void)(__bridge_transfer LCPreviewTextureBox *)tex_handle;
}

void lc_preview_texture_size(void *tex_handle, uint32_t *w, uint32_t *h, uint32_t *is_float) {
    if (tex_handle == NULL) return;
    LCPreviewTextureBox *box = (__bridge LCPreviewTextureBox *)tex_handle;
    if (w != NULL) *w = box.width;
    if (h != NULL) *h = box.height;
    if (is_float != NULL) *is_float = box.isFloat ? 1 : 0;
}

/// 回读 f32 纹理子区域（纹理坐标原点左上，与位图一致；由调用方按需处理 CI 的 flipY）。
int lc_preview_texture_read_f32(void *tex_handle, uint32_t x, uint32_t y, uint32_t w, uint32_t h, float *out) {
    if (tex_handle == NULL || out == NULL || w == 0 || h == 0) return LC_PM_BAD_ARG;
    LCPreviewTextureBox *box = (__bridge LCPreviewTextureBox *)tex_handle;
    if (!box.isFloat || (uint64_t)x + w > box.width || (uint64_t)y + h > box.height) return LC_PM_BAD_ARG;
    [box.texture getBytes:out bytesPerRow:(NSUInteger)w * 4 * sizeof(float)
               fromRegion:MTLRegionMake2D(x, y, w, h) mipmapLevel:0];
    return LC_PM_OK;
}

/// 线性 f32 纹理 → RGBA8 sRGB（Keep alpha 规则与 to_srgb8 相同）。
int lc_preview_texture_to_srgb8(void *session_handle, void *tex_handle, uint8_t *out) {
    if (session_handle == NULL || tex_handle == NULL || out == NULL) return LC_PM_BAD_ARG;
    @autoreleasepool {
        LCPreviewSession *session = (__bridge LCPreviewSession *)session_handle;
        LCPreviewTextureBox *box = (__bridge LCPreviewTextureBox *)tex_handle;
        if (!box.isFloat) return LC_PM_BAD_ARG;
        id<MTLComputePipelineState> pipe = LCGetDisplayPipeline(session);
        if (pipe == nil) return LC_PM_PIPELINE_FAIL;
        NSUInteger length = (NSUInteger)box.width * box.height * 4;
        id<MTLBuffer> buffer = [session.device newBufferWithLength:length options:MTLResourceStorageModeShared];
        if (buffer == nil) return LC_PM_TEXTURE_FAIL;
        id<MTLCommandBuffer> cb = [session.queue commandBuffer];
        id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
        if (cb == nil || enc == nil) return LC_PM_RENDER_FAIL;
        [enc setComputePipelineState:pipe];
        [enc setTexture:box.texture atIndex:0];
        [enc setBuffer:buffer offset:0 atIndex:0];
        [enc dispatchThreads:MTLSizeMake(box.width, box.height, 1) threadsPerThreadgroup:MTLSizeMake(16, 16, 1)];
        [enc endEncoding];
        [cb commit];
        [cb waitUntilCompleted];
        if (cb.status != MTLCommandBufferStatusCompleted) return LC_PM_RENDER_FAIL;
        memcpy(out, buffer.contents, length);
        return LC_PM_OK;
    }
}

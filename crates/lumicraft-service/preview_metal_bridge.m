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
#include <stdio.h>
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

/// 纹理存储模式：统一内存（Apple 芯片 / Intel 集显）可直接共享；独立显卡（AMD 等）不支持共享纹理，
/// 必须使用托管模式并在 GPU 写入后经 blit 同步，否则上传与回读都会静默得到零值。
static MTLStorageMode LCTextureStorageMode(id<MTLDevice> device) {
    return device.hasUnifiedMemory ? MTLStorageModeShared : MTLStorageModeManaged;
}

/// 二维线程组调度：始终按 16×16 向上取整派发，不依赖非均匀线程组特性；
/// 各内核均带 gid 越界返回，多派发的边缘线程不会越界读写。
static void LCDispatch2D(id<MTLComputeCommandEncoder> enc, uint32_t w, uint32_t h) {
    if (w == 0u || h == 0u) return;
    const uint32_t tile = 16u;
    MTLSize groups = MTLSizeMake(((NSUInteger)w + tile - 1u) / tile,
                                 ((NSUInteger)h + tile - 1u) / tile, 1);
    [enc dispatchThreadgroups:groups threadsPerThreadgroup:MTLSizeMake(tile, tile, 1)];
}

/// 托管纹理的 GPU 写入在 CPU getBytes 之前必须显式同步；共享纹理本身一致性由系统保证。
static int LCSyncTextureForCPURead(id<MTLTexture> tex) {
    if (tex == nil) return LC_PM_BAD_ARG;
    if (tex.storageMode != MTLStorageModeManaged) return LC_PM_OK;
    id<MTLDevice> device = tex.device;
    id<MTLCommandQueue> queue = device != nil ? [device newCommandQueue] : nil;
    if (queue == nil) return LC_PM_RENDER_FAIL;
    id<MTLCommandBuffer> cb = [queue commandBuffer];
    id<MTLBlitCommandEncoder> blit = cb != nil ? [cb blitCommandEncoder] : nil;
    if (cb == nil || blit == nil) return LC_PM_RENDER_FAIL;
    [blit synchronizeResource:tex];
    [blit endEncoding];
    [cb commit];
    [cb waitUntilCompleted];
    return cb.status == MTLCommandBufferStatusCompleted ? LC_PM_OK : LC_PM_RENDER_FAIL;
}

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
@property (nonatomic, assign) BOOL hasApplied;
@property (nonatomic, assign) float appliedExposure;
@property (nonatomic, assign) float appliedTemperature;
@property (nonatomic, assign) float appliedTint;
@property (nonatomic, assign) float appliedScale;
@property (nonatomic, assign) uint32_t appliedOrientation;
@property (nonatomic, assign) uint32_t appliedHighlightRecovery;
@property (nonatomic, assign) float appliedLuminanceDenoise;
@property (nonatomic, assign) float appliedColorDenoise;
@property (nonatomic, assign) float appliedSharpness;
@property (nonatomic, assign) uint32_t appliedLensCorrection;
@property (nonatomic, assign) BOOL hasAppliedDevelop;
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

typedef struct {
    uint32_t dst_width;
    uint32_t dst_height;
    uint32_t src_x;
    uint32_t src_y;
    uint32_t src_flip_y;
    float coord_ox;
    float coord_oy;
    float exposure_gain;
    uint32_t has_wb;
    float wb_r;
    float wb_g;
    float wb_b;
    uint32_t has_light;
    float light_brightness;
    float light_highlights;
    float light_shadows;
    float light_whites;
    float light_blacks;
    uint32_t has_contrast;
    float contrast;
    uint32_t has_vibrance;
    float vibrance;
    uint32_t has_saturation;
    float saturation;
    uint32_t has_luma_curve;
    uint32_t has_rgb_curve;
    uint32_t has_red_curve;
    uint32_t has_green_curve;
    uint32_t has_blue_curve;
    uint32_t lut_count;
    uint32_t lut_sizes[4];
    float lut_strengths[4];
    uint32_t lut_interpretations[4];
    uint32_t lut_offsets[4];
    uint32_t has_mix;
    float mix_bands[24]; // 8 × (hue_shift 度, saturation, lightness)，后两项为原始整数
    uint32_t has_split;
    float split_center;
    float split_width;
    float split_softness;
    float split_hue_shift;
    float split_saturation;
    float split_lightness;
    uint32_t has_grading;
    float grading_bands[12]; // 4 区（总体、阴影、中间调、高光）× (hue_shift, saturation, lightness)
    float grading_balance;
    float grading_mix;
    uint32_t has_mono;
    float mono_weights[8];
    uint32_t run_base;
    uint32_t run_color;
    uint32_t local_count;
    uint32_t has_hdr;
    float hdr_ev;
    uint32_t color_op_count;
    uint32_t has_film_texture;
    float film_texture;
} LcrColorParams;

typedef struct {
    uint32_t kind;
    uint32_t i0;
    uint32_t i1;
    float weight;
    float f0;
    float f1;
    float f2;
    float f3;
    float f4;
    float f5;
    float f6;
    float f7;
} LcrColorOp;

typedef struct {
    uint32_t origin_x;
    uint32_t origin_y;
    uint32_t full_w;
    uint32_t full_h;
    uint32_t has_film_grain;
    float film_grain;
    uint32_t film_grain_step;
    uint32_t film_seed_hi;
    uint32_t film_seed_lo;
    uint32_t has_fade;
    float fade;
    uint32_t has_vignette;
    float vig_strength;
    float vig_inner;
    float vig_outer;
    uint32_t has_spot;
    float spot_strength;
    float spot_r;
    float spot_g;
    float spot_b;
    float spot_cx;
    float spot_cy;
    float spot_rx;
    float spot_ry;
    float spot_feather;
    float spot_rot;
    uint32_t has_leak;
    float leak_strength;
    float leak_r;
    float leak_g;
    float leak_b;
    float leak_cx;
    float leak_cy;
    float leak_rx;
    float leak_ry;
    float leak_feather;
    float leak_rot;
    uint32_t has_local_light;
    float llight_strength;
    float llight_ev;
    float llight_cx;
    float llight_cy;
    float llight_rx;
    float llight_ry;
    float llight_feather;
    float llight_rot;
    uint32_t has_effect_grain;
    float effect_grain;
    uint32_t effect_grain_step;
    uint32_t effect_seed_hi;
    uint32_t effect_seed_lo;
} LcrFinishParams;

typedef struct {
    uint32_t width;
    uint32_t height;
} LcrGlowFieldParams;

typedef struct {
    uint32_t width;
    uint32_t height;
    uint32_t radius;
    uint32_t horizontal;
} LcrGlowBlurParams;

typedef struct {
    uint32_t width;
    uint32_t height;
    float strength;
} LcrGlowApplyParams;

typedef struct {
    uint32_t kind; // 0 线性：a=start,b=end；1 径向：a=center,b=(radius_x,radius_y)
    float a_x;
    float a_y;
    float b_x;
    float b_y;
    float feather;
    float ev;
    float highlights;
    float shadows;
} LcrLocalRegion;

typedef struct {
    uint32_t width;
    uint32_t height;
    uint32_t has_denoise;
    float denoise;
    uint32_t has_dehaze;
    float dehaze;
    uint32_t has_clarity;
    float clarity;
    uint32_t has_texture;
    float texture;
    uint32_t has_sharpen;
    float sharpen;
} LcrNeighborhoodParams;

typedef struct {
    uint32_t width;
    uint32_t height;
    uint32_t radius;
    uint32_t select; // 0 亮度，1 最小通道
} LcrNbBoxParams;

typedef struct {
    uint32_t src_x;
    uint32_t src_y;
    uint32_t src_w;
    uint32_t src_h;
    uint32_t dst_w;
    uint32_t dst_h;
} LcrScaleParams;

typedef struct {
    uint32_t x;
    uint32_t y;
    uint32_t width;
    uint32_t height;
    uint32_t stride;
    uint32_t slots;
} LcrSampleParams;

typedef struct {
    uint32_t width;
    uint32_t height;
    uint32_t mode; // 0 去雾，1 清晰度，2 纹理
    float amount;
} LcrNbApplyParams;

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

static const char *kColorChainKernelSource =
    "#include <metal_stdlib>\n"
    "using namespace metal;\n"
    "struct LcrColorParams {\n"
    "    uint dst_width; uint dst_height; uint src_x; uint src_y; uint src_flip_y;\n"
    "    float coord_ox; float coord_oy; float exposure_gain;\n"
    "    uint has_wb; float wb_r; float wb_g; float wb_b;\n"
    "    uint has_light; float light_brightness; float light_highlights; float light_shadows; float light_whites; float light_blacks;\n"
    "    uint has_contrast; float contrast;\n"
    "    uint has_vibrance; float vibrance;\n"
    "    uint has_saturation; float saturation;\n"
    "    uint has_luma_curve; uint has_rgb_curve; uint has_red_curve; uint has_green_curve; uint has_blue_curve;\n"
    "    uint lut_count; uint lut_sizes[4]; float lut_strengths[4]; uint lut_interpretations[4]; uint lut_offsets[4];\n"
    "    uint has_mix; float mix_bands[24];\n"
    "    uint has_split; float split_center; float split_width; float split_softness; float split_hue_shift; float split_saturation; float split_lightness;\n"
    "    uint has_grading; float grading_bands[12]; float grading_balance; float grading_mix;\n"
    "    uint has_mono; float mono_weights[8];\n"
    "    uint run_base; uint run_color;\n"
    "    uint local_count;\n"
    "    uint has_hdr; float hdr_ev;\n"
    "    uint color_op_count;\n"
    "    uint has_film_texture; float film_texture;\n"
    "};\n"
    "struct LcrLocalRegion {\n"
    "    uint kind; float a_x; float a_y; float b_x; float b_y; float feather; float ev; float highlights; float shadows;\n"
    "};\n"
    "struct LcrColorOp {\n"
    "    uint kind; uint i0; uint i1; float weight;\n"
    "    float f0; float f1; float f2; float f3; float f4; float f5; float f6; float f7;\n"
    "};\n"
    "constant float LC_EPS = 1.1920928955078125e-7f;\n"
    "inline float lc_luma(float r, float g, float b) { return 0.2126f * r + 0.7152f * g + 0.0722f * b; }\n"
    "inline float lc_smooth(float t) { t = clamp(t, 0.0f, 1.0f); return t * t * (3.0f - 2.0f * t); }\n"
    "inline float lc_smooth_ab(float a, float b, float x) { return lc_smooth((x - a) / (b - a)); }\n"
    "inline float lc_rem(float v, float m) { float r = fmod(v, m); return r < 0.0f ? r + m : r; }\n"
    "inline float lc_enc(float v) {\n"
    "    if (v < 0.0f) return -lc_enc(-v);\n"
    "    return v <= 0.0031308f ? v * 12.92f : 1.055f * powr(v, 1.0f / 2.4f) - 0.055f;\n"
    "}\n"
    "inline float lc_dec(float v) {\n"
    "    if (v < 0.0f) return -lc_dec(-v);\n"
    "    return v <= 0.04045f ? v / 12.92f : powr((v + 0.055f) / 1.055f, 2.4f);\n"
    "}\n"
    "inline float lc_curve(device const float *lut, float code) {\n"
    "    if (code <= 0.0f) return lut[0] + code;\n"
    "    if (code >= 1.0f) return lut[4096] + code - 1.0f;\n"
    "    float scaled = code * 4096.0f;\n"
    "    float idxf = floor(scaled);\n"
    "    float frac = scaled - idxf;\n"
    "    uint idx = min((uint)idxf, 4095u);\n"
    "    float lo = lut[idx];\n"
    "    float hi = lut[idx + 1];\n"
    "    return lo + (hi - lo) * frac;\n"
    "}\n"
    "inline float lc_hue_deg(float3 proxy, float chroma) {\n"
    "    float sector;\n"
    "    if (proxy.r >= proxy.g && proxy.r >= proxy.b) sector = (proxy.g - proxy.b) / chroma;\n"
    "    else if (proxy.g >= proxy.b) sector = (proxy.b - proxy.r) / chroma + 2.0f;\n"
    "    else sector = (proxy.r - proxy.g) / chroma + 4.0f;\n"
    "    return min(lc_rem(sector, 6.0f) * 60.0f, 360.0f - LC_EPS);\n"
    "}\n"
    "inline float lc_sat(float chroma, float lightness) {\n"
    "    float denom = 1.0f - fabs(2.0f * lightness - 1.0f);\n"
    "    return denom <= 1e-6f ? 0.0f : clamp(chroma / denom, 0.0f, 1.0f);\n"
    "}\n"
    "inline float lc_gate(float chroma) { return lc_smooth(min(chroma / 0.10f, 1.0f)); }\n"
    "inline float lc_shift_bound(float v, float amount) {\n"
    "    float moved = amount >= 0.0f ? v + (1.0f - v) * amount : v * (1.0f + amount);\n"
    "    return clamp(moved, 0.0f, 1.0f);\n"
    "}\n"
    "inline float3 lc_hsl_to_rgb(float hue, float saturation, float lightness) {\n"
    "    float chroma = (1.0f - fabs(2.0f * lightness - 1.0f)) * saturation;\n"
    "    float sector = hue / 60.0f;\n"
    "    float second = chroma * (1.0f - fabs(lc_rem(sector, 2.0f) - 1.0f));\n"
    "    float3 rgb;\n"
    "    if (sector < 1.0f) rgb = float3(chroma, second, 0.0f);\n"
    "    else if (sector < 2.0f) rgb = float3(second, chroma, 0.0f);\n"
    "    else if (sector < 3.0f) rgb = float3(0.0f, chroma, second);\n"
    "    else if (sector < 4.0f) rgb = float3(0.0f, second, chroma);\n"
    "    else if (sector < 5.0f) rgb = float3(second, 0.0f, chroma);\n"
    "    else rgb = float3(chroma, 0.0f, second);\n"
    "    return rgb + (lightness - chroma * 0.5f);\n"
    "}\n"
    "inline void lc_band_pair(float hue, thread uint &low, thread uint &high, thread float &t) {\n"
    "    const float centers[8] = {0.0f, 30.0f, 60.0f, 120.0f, 180.0f, 240.0f, 280.0f, 320.0f};\n"
    "    for (uint i = 1; i < 8; ++i) {\n"
    "        if (hue < centers[i]) {\n"
    "            low = i - 1; high = i; t = (hue - centers[i - 1]) / (centers[i] - centers[i - 1]); return;\n"
    "        }\n"
    "    }\n"
    "    low = 7; high = 0; t = (hue - centers[7]) / (360.0f - centers[7]);\n"
    "}\n"
    "inline float lc_linear_weight(float px, float py, float sx, float sy, float ex, float ey) {\n"
    "    float dx = ex - sx; float dy = ey - sy; float denom = dx * dx + dy * dy;\n"
    "    if (denom == 0.0f) return 1.0f;\n"
    "    return clamp(((px - sx) * dx + (py - sy) * dy) / denom, 0.0f, 1.0f);\n"
    "}\n"
    "inline float lc_radial_weight(float px, float py, float cx, float cy, float rx, float ry, float feather) {\n"
    "    float nx = (px - cx) / rx; float ny = (py - cy) / ry;\n"
    "    float d = sqrt(nx * nx + ny * ny);\n"
    "    if (feather <= 0.0f) return d <= 1.0f ? 1.0f : 0.0f;\n"
    "    float inner = 1.0f - feather;\n"
    "    if (d <= inner) return 1.0f;\n"
    "    if (d >= 1.0f) return 0.0f;\n"
    "    return 1.0f - lc_smooth_ab(inner, 1.0f, d);\n"
    "}\n"
    "inline float lc_enc_pin(float v) { if (v == 0.0f) return 0.0f; if (v == 1.0f) return 1.0f; return lc_enc(v); }\n"
    "inline float lc_dec_pin(float v) { if (v == 0.0f) return 0.0f; if (v == 1.0f) return 1.0f; return lc_dec(v); }\n"
    "inline float3 lc_lut_sample(device const float *lut, uint n, float3 rgb) {\n"
    "    float last = (float)(n - 1u);\n"
    "    float fx = rgb.r * last; float fy = rgb.g * last; float fz = rgb.b * last;\n"
    "    float bx = floor(fx); float by = floor(fy); float bz = floor(fz);\n"
    "    uint x0 = min((uint)bx, n - 1u); uint y0 = min((uint)by, n - 1u); uint z0 = min((uint)bz, n - 1u);\n"
    "    float tx = fx - bx; float ty = fy - by; float tz = fz - bz;\n"
    "    uint x1 = min(x0 + 1u, n - 1u); uint y1 = min(y0 + 1u, n - 1u); uint z1 = min(z0 + 1u, n - 1u);\n"
    "    float3 out = float3(0.0f);\n"
    "    for (uint c = 0; c < 3u; ++c) {\n"
    "        uint i000 = (((z0 * n + y0) * n + x0) * 3u + c);\n"
    "        uint i100 = (((z0 * n + y0) * n + x1) * 3u + c);\n"
    "        uint i010 = (((z0 * n + y1) * n + x0) * 3u + c);\n"
    "        uint i110 = (((z0 * n + y1) * n + x1) * 3u + c);\n"
    "        uint i001 = (((z1 * n + y0) * n + x0) * 3u + c);\n"
    "        uint i101 = (((z1 * n + y0) * n + x1) * 3u + c);\n"
    "        uint i011 = (((z1 * n + y1) * n + x0) * 3u + c);\n"
    "        uint i111 = (((z1 * n + y1) * n + x1) * 3u + c);\n"
    "        float c00 = lut[i000] * (1.0f - tx) + lut[i100] * tx;\n"
    "        float c10 = lut[i010] * (1.0f - tx) + lut[i110] * tx;\n"
    "        float c01 = lut[i001] * (1.0f - tx) + lut[i101] * tx;\n"
    "        float c11 = lut[i011] * (1.0f - tx) + lut[i111] * tx;\n"
    "        float c0 = c00 * (1.0f - ty) + c10 * ty;\n"
    "        float c1 = c01 * (1.0f - ty) + c11 * ty;\n"
    "        out[c] = c0 * (1.0f - tz) + c1 * tz;\n"
    "    }\n"
    "    return out;\n"
    "}\n"
    "inline float3 lc_srgb_to_p3(float3 c) {\n"
    "    return float3(0.8224621f * c.r + 0.177538f * c.g, 0.0331942f * c.r + 0.9668058f * c.g, 0.0170827f * c.r + 0.0723974f * c.g + 0.9105199f * c.b);\n"
    "}\n"
    "inline float3 lc_p3_to_srgb(float3 c) {\n"
    "    return float3(1.2249401f * c.r - 0.2249401f * c.g, -0.0420569f * c.r + 1.0420569f * c.g, -0.0196376f * c.r - 0.0786361f * c.g + 1.0982736f * c.b);\n"
    "}\n"
    "inline float3 lc_cc_proxy(float3 rgb) {\n"
    "    return clamp(float3(lc_enc(rgb.r), lc_enc(rgb.g), lc_enc(rgb.b)), 0.0f, 1.0f);\n"
    "}\n"
    "inline void lc_cc_hsl(float3 proxy, thread float &hue, thread float &saturation, thread float &lightness) {\n"
    "    float mx = max(max(proxy.r, proxy.g), proxy.b);\n"
    "    float mn = min(min(proxy.r, proxy.g), proxy.b);\n"
    "    float chroma = mx - mn;\n"
    "    if (chroma <= 1e-6f) { hue = 0.0f; } else {\n"
    "        float sector;\n"
    "        if (proxy.r >= proxy.g && proxy.r >= proxy.b) sector = (proxy.g - proxy.b) / chroma;\n"
    "        else if (proxy.g >= proxy.b) sector = (proxy.b - proxy.r) / chroma + 2.0f;\n"
    "        else sector = (proxy.r - proxy.g) / chroma + 4.0f;\n"
    "        hue = min(lc_rem(sector, 6.0f) * 60.0f, 360.0f - LC_EPS);\n"
    "    }\n"
    "    lightness = (mx + mn) * 0.5f;\n"
    "    float denom = 1.0f - fabs(2.0f * lightness - 1.0f);\n"
    "    saturation = denom <= 1e-6f ? 0.0f : clamp(chroma / denom, 0.0f, 1.0f);\n"
    "}\n"
    "inline float lc_cc_hue_delta(float from, float to) {\n"
    "    float d = lc_rem(to - from, 360.0f);\n"
    "    return d > 180.0f ? d - 360.0f : d;\n"
    "}\n"
    "inline float lc_cc_working_weight(float3 rgb) {\n"
    "    float y = lc_luma(rgb.r, rgb.g, rgb.b);\n"
    "    if (!isfinite(y) || y >= 1.0f) return 0.0f;\n"
    "    if (y <= 0.9f) return 1.0f;\n"
    "    float t = clamp((y - 0.9f) / 0.1f, 0.0f, 1.0f);\n"
    "    return 1.0f - t * t * (3.0f - 2.0f * t);\n"
    "}\n"
    "inline float3 lc_cc_write_delta(float3 rgb, float3 before, float3 mapped) {\n"
    "    return rgb + float3(lc_dec(mapped.r) - lc_dec(before.r), lc_dec(mapped.g) - lc_dec(before.g), lc_dec(mapped.b) - lc_dec(before.b));\n"
    "}\n"
    "inline float3 lc_apply_color_ops(device const LcrColorOp *ops, device const float *stops, uint count, float3 rgb) {\n"
    "    for (uint i = 0; i < count; ++i) {\n"
    "        LcrColorOp op = ops[i];\n"
    "        float weight = op.weight;\n"
    "        if (weight <= 0.0f) continue;\n"
    "        uint kind = op.kind;\n"
    "        if (kind == 0u) {\n"
    "            if (op.i1 == 0u) continue;\n"
    "            float3 proxy = lc_cc_proxy(rgb);\n"
    "            float hue; float sat; float light;\n"
    "            lc_cc_hsl(proxy, hue, sat, light);\n"
    "            uint pos = (uint)clamp(floor(light * 1000.0f + 0.5f), 0.0f, 65535.0f);\n"
    "            uint last = (op.i0 + op.i1 - 1u) * 4u;\n"
    "            float3 mapped = float3(stops[last + 1u], stops[last + 2u], stops[last + 3u]) / 255.0f;\n"
    "            for (uint j = 0; j + 1u < op.i1; ++j) {\n"
    "                uint base = (op.i0 + j) * 4u;\n"
    "                float bpos = stops[base + 4u];\n"
    "                if ((float)pos <= bpos) {\n"
    "                    float apos = stops[base];\n"
    "                    float span = bpos - apos;\n"
    "                    float t = span <= 0.0f ? 0.0f : clamp(((float)pos - apos) / span, 0.0f, 1.0f);\n"
    "                    t = lc_smooth(t);\n"
    "                    float3 ca = float3(stops[base + 1u], stops[base + 2u], stops[base + 3u]);\n"
    "                    float3 cb = float3(stops[base + 5u], stops[base + 6u], stops[base + 7u]);\n"
    "                    mapped = (ca + (cb - ca) * t) / 255.0f;\n"
    "                    break;\n"
    "                }\n"
    "            }\n"
    "            rgb = lc_cc_write_delta(rgb, proxy, proxy + (mapped - proxy) * weight);\n"
    "        } else if (kind == 1u) {\n"
    "            float3 proxy = lc_cc_proxy(rgb);\n"
    "            float hue; float sat; float light;\n"
    "            lc_cc_hsl(proxy, hue, sat, light);\n"
    "            float balance = op.f6 / 1000.0f;\n"
    "            float width = max(op.f7 / 1000.0f, 0.02f);\n"
    "            float t = lc_smooth(clamp((light - balance) / width + 0.5f, 0.0f, 1.0f));\n"
    "            float3 shadow = float3(op.f0, op.f1, op.f2) / 255.0f;\n"
    "            float3 highlight = float3(op.f3, op.f4, op.f5) / 255.0f;\n"
    "            float3 target = proxy + ((shadow + (highlight - shadow) * t) - proxy) * weight;\n"
    "            rgb = lc_cc_write_delta(rgb, proxy, target);\n"
    "        } else if (kind == 2u) {\n"
    "            float3 proxy = lc_cc_proxy(rgb);\n"
    "            float hue; float sat; float light;\n"
    "            lc_cc_hsl(proxy, hue, sat, light);\n"
    "            float mx = max(max(proxy.r, proxy.g), proxy.b);\n"
    "            float mn = min(min(proxy.r, proxy.g), proxy.b);\n"
    "            float chroma = mx - mn;\n"
    "            if (chroma <= 1e-6f) continue;\n"
    "            float diff = fabs(hue - op.f0);\n"
    "            diff = min(diff, 360.0f - diff);\n"
    "            float half_width = (op.f1 / 1000.0f) * 180.0f;\n"
    "            float feather = (op.f2 / 1000.0f) * 180.0f;\n"
    "            float inside = 1.0f - lc_smooth(clamp((diff - half_width) / max(feather, 1.0f), 0.0f, 1.0f));\n"
    "            float gate = lc_gate(chroma);\n"
    "            float reduced = sat * (1.0f - (1.0f - inside) * weight * gate);\n"
    "            float3 mapped = lc_hsl_to_rgb(hue, reduced, light);\n"
    "            rgb = lc_cc_write_delta(rgb, proxy, mapped);\n"
    "        } else if (kind == 3u || kind == 4u) {\n"
    "            float3 proxy = lc_cc_proxy(rgb);\n"
    "            float hue; float sat; float light;\n"
    "            lc_cc_hsl(proxy, hue, sat, light);\n"
    "            float t = kind == 4u ? lc_smooth(light) : light;\n"
    "            float hue_deg = op.f0 + (op.f2 - op.f0) * t;\n"
    "            float sat2 = (op.f1 + (op.f3 - op.f1) * t) / 100.0f;\n"
    "            float3 tinted = lc_hsl_to_rgb(hue_deg, sat2, light);\n"
    "            rgb = lc_cc_write_delta(rgb, proxy, proxy + (tinted - proxy) * weight);\n"
    "        } else if (kind == 5u) {\n"
    "            float decay = lc_cc_working_weight(rgb);\n"
    "            if (decay <= 0.0f) continue;\n"
    "            float y = lc_luma(rgb.r, rgb.g, rgb.b);\n"
    "            if (!(y > 0.0f) || !isfinite(y)) continue;\n"
    "            float input = floor(y * 1000.0f + 0.5f);\n"
    "            if (input > 65535.0f) input = 65535.0f;\n"
    "            float a_in = op.f0; float a_out = op.f1;\n"
    "            float b_in = op.f2; float b_out = op.f3;\n"
    "            float c_in = op.f4; float c_out = op.f5;\n"
    "            float mapped_ticks;\n"
    "            if (input <= a_in) {\n"
    "                mapped_ticks = a_out * input / max(a_in, 1.0f);\n"
    "            } else if (input <= b_in) {\n"
    "                float t = (input - a_in) / max(b_in - a_in, 1.0f);\n"
    "                mapped_ticks = a_out + (b_out - a_out) * t;\n"
    "            } else if (input <= c_in) {\n"
    "                float t = (input - b_in) / max(c_in - b_in, 1.0f);\n"
    "                mapped_ticks = b_out + (c_out - b_out) * t;\n"
    "            } else {\n"
    "                float t = (input - c_in) / max(1000.0f - c_in, 1.0f);\n"
    "                mapped_ticks = c_out + (1000.0f - c_out) * t;\n"
    "            }\n"
    "            float target_y = max(mapped_ticks / 1000.0f, 0.0f);\n"
    "            float scale = 1.0f + (target_y / y - 1.0f) * weight * decay;\n"
    "            rgb *= scale;\n"
    "        } else if (kind == 6u) {\n"
    "            float decay = lc_cc_working_weight(rgb);\n"
    "            if (decay <= 0.0f) continue;\n"
    "            float3 proxy = lc_cc_proxy(rgb);\n"
    "            float hue; float sat; float light;\n"
    "            lc_cc_hsl(proxy, hue, sat, light);\n"
    "            float mx = max(max(proxy.r, proxy.g), proxy.b);\n"
    "            float mn = min(min(proxy.r, proxy.g), proxy.b);\n"
    "            float chroma = mx - mn;\n"
    "            if (chroma <= 1e-6f) continue;\n"
    "            float gate = lc_gate(chroma);\n"
    "            float neutral_gate = op.i0 != 0u ? gate : 1.0f;\n"
    "            float region_hue; float region_weight;\n"
    "            if (light < 0.34f) {\n"
    "                region_hue = op.f0; region_weight = op.f1;\n"
    "            } else if (light < 0.66f) {\n"
    "                float t = (light - 0.34f) / 0.32f;\n"
    "                region_hue = op.f0 + lc_cc_hue_delta(op.f0, op.f2) * t;\n"
    "                region_weight = floor(op.f1 + (op.f3 - op.f1) * t + 0.5f);\n"
    "            } else {\n"
    "                float t = clamp((light - 0.66f) / 0.34f, 0.0f, 1.0f);\n"
    "                region_hue = op.f2 + lc_cc_hue_delta(op.f2, op.f4) * t;\n"
    "                region_weight = floor(op.f3 + (op.f5 - op.f3) * t + 0.5f);\n"
    "            }\n"
    "            float direction = lc_cc_hue_delta(hue, region_hue) * (region_weight / 1000.0f);\n"
    "            float shift = direction * weight * decay * gate * neutral_gate;\n"
    "            float3 mapped = lc_hsl_to_rgb(lc_rem(hue + shift, 360.0f), sat, light);\n"
    "            rgb = lc_cc_write_delta(rgb, proxy, mapped);\n"
    "        } else if (kind == 7u) {\n"
    "            float decay = lc_cc_working_weight(rgb);\n"
    "            if (decay <= 0.0f) continue;\n"
    "            float3 proxy = lc_cc_proxy(rgb);\n"
    "            float hue; float sat; float light;\n"
    "            lc_cc_hsl(proxy, hue, sat, light);\n"
    "            float mx = max(max(proxy.r, proxy.g), proxy.b);\n"
    "            float mn = min(min(proxy.r, proxy.g), proxy.b);\n"
    "            float chroma = mx - mn;\n"
    "            if (chroma <= 1e-6f) continue;\n"
    "            float gain = op.f0 / 1000.0f;\n"
    "            float target_sat = clamp(sat * gain, 0.0f, 1.0f);\n"
    "            float gate = lc_gate(chroma);\n"
    "            float neutral_gate = op.i0 != 0u ? gate : 1.0f;\n"
    "            float effective = sat + (target_sat - sat) * weight * decay * neutral_gate;\n"
    "            float3 mapped = lc_hsl_to_rgb(hue, effective, light);\n"
    "            rgb = lc_cc_write_delta(rgb, proxy, mapped);\n"
    "        }\n"
    "    }\n"
    "    return rgb;\n"
    "}\n"
    "kernel void lc_color_chain(texture2d<float, access::read> src [[texture(0)]],\n"
    "                           texture2d<float, access::write> dst [[texture(1)]],\n"
    "                           constant LcrColorParams &p [[buffer(0)]],\n"
    "                           device const float *luts [[buffer(1)]],\n"
    "                           device const LcrLocalRegion *locals [[buffer(2)]],\n"
    "                           device const float *lut [[buffer(3)]],\n"
    "                           device const LcrColorOp *ops [[buffer(4)]],\n"
    "                           device const float *stops [[buffer(5)]],\n"
    "                           uint2 gid [[thread_position_in_grid]]) {\n"
    "    if (gid.x >= p.dst_width || gid.y >= p.dst_height) return;\n"
    "    uint tx = p.src_x + gid.x;\n"
    "    uint ty = p.src_y + gid.y;\n"
    "    if (p.src_flip_y != 0u) ty = src.get_height() - 1u - ty;\n"
    "    float4 px = src.read(uint2(tx, ty));\n"
    "    float3 rgb = px.rgb;\n"
    "    if (p.run_base != 0u) {\n"
    "    rgb *= p.exposure_gain;\n"
    "    if (p.has_wb != 0u) rgb *= float3(p.wb_r, p.wb_g, p.wb_b);\n"
    "    if (p.has_hdr != 0u) {\n"
    "        float hy = lc_luma(rgb.r, rgb.g, rgb.b);\n"
    "        if (hy > 1.0f) {\n"
    "            float hx = hy - 1.0f;\n"
    "            float hyp = 1.0f + hx * exp2(p.hdr_ev * hx / (hx + 0.25f));\n"
    "            rgb *= hyp / hy;\n"
    "        }\n"
    "    }\n"
    "    if (p.has_light != 0u) {\n"
    "        float y = lc_luma(rgb.r, rgb.g, rgb.b);\n"
    "        float brightness = lc_smooth_ab(0.015f, 0.10f, y) * (1.0f - lc_smooth_ab(0.40f, 0.90f, y));\n"
    "        float highlights = lc_smooth_ab(0.45f, 0.80f, y);\n"
    "        float shadows = 1.0f - lc_smooth_ab(0.08f, 0.35f, y);\n"
    "        float whites = lc_smooth_ab(0.78f, 0.97f, y);\n"
    "        float blacks = 1.0f - lc_smooth_ab(0.015f, 0.09f, y);\n"
    "        float exponent = 0.40f * p.light_brightness * brightness\n"
    "            + 0.50f * p.light_highlights * highlights\n"
    "            + 0.55f * p.light_shadows * shadows\n"
    "            + 0.42f * p.light_whites * whites\n"
    "            + 0.45f * p.light_blacks * blacks;\n"
    "        rgb *= exp2(exponent);\n"
    "    }\n"
    "    if (p.has_contrast != 0u) {\n"
    "        float y = lc_luma(rgb.r, rgb.g, rgb.b);\n"
    "        float anchor = clamp(log2(max(y, 1.0e-6f) / 0.18f), -2.0f, 2.0f);\n"
    "        rgb *= exp2(0.30f * p.contrast * anchor / 2.0f);\n"
    "    }\n"
    "    if (p.has_vibrance != 0u) {\n"
    "        float mx = max(max(rgb.r, rgb.g), rgb.b);\n"
    "        float mn = min(min(rgb.r, rgb.g), rgb.b);\n"
    "        float sv = (mx - mn) / max(mx, 1.0e-6f);\n"
    "        float gain = 1.0f + 0.60f * p.vibrance * (1.0f - lc_smooth_ab(0.18f, 0.70f, sv));\n"
    "        float y = lc_luma(rgb.r, rgb.g, rgb.b);\n"
    "        rgb = float3(y) + (rgb - float3(y)) * gain;\n"
    "    }\n"
    "    if (p.has_saturation != 0u) {\n"
    "        float gain = 1.0f + 0.60f * p.saturation;\n"
    "        float y = lc_luma(rgb.r, rgb.g, rgb.b);\n"
    "        rgb = float3(y) + (rgb - float3(y)) * gain;\n"
    "    }\n"
    "    }\n"
    "    if (p.run_color != 0u) {\n"
    "    if (p.has_luma_curve != 0u) {\n"
    "        float ly = lc_luma(rgb.r, rgb.g, rgb.b);\n"
    "        float code = lc_enc(ly);\n"
    "        float new_y = lc_dec(lc_curve(luts, code));\n"
    "        rgb += (new_y - ly);\n"
    "    }\n"
    "    if (p.has_rgb_curve != 0u || p.has_red_curve != 0u || p.has_green_curve != 0u || p.has_blue_curve != 0u) {\n"
    "        uint flags = p.has_red_curve | (p.has_green_curve << 1) | (p.has_blue_curve << 2);\n"
    "        for (uint c = 0; c < 3; ++c) {\n"
    "            bool has_ch = ((flags >> c) & 1u) != 0u;\n"
    "            if (p.has_rgb_curve == 0u && !has_ch) continue;\n"
    "            float code = lc_enc(rgb[c]);\n"
    "            if (p.has_rgb_curve != 0u) code = lc_curve(luts + 4097, code);\n"
    "            if (has_ch) code = lc_curve(luts + (size_t)(2 + c) * 4097, code);\n"
    "            rgb[c] = lc_dec(code);\n"
    "        }\n"
    "    }\n"
    "    if (p.lut_count > 0u) {\n"
    "        for (uint lut_index = 0u; lut_index < p.lut_count; ++lut_index) {\n"
    "            if (!(rgb.r >= 0.0f && rgb.g >= 0.0f && rgb.b >= 0.0f && rgb.r <= 1.0f && rgb.g <= 1.0f && rgb.b <= 1.0f)) {\n"
    "                continue;\n"
    "            }\n"
    "            uint lsize = p.lut_sizes[lut_index];\n"
    "            uint linterp = p.lut_interpretations[lut_index];\n"
    "            device const float *lbase = lut + p.lut_offsets[lut_index];\n"
    "            float3 enc;\n"
    "            if (linterp == 1u) {\n"
    "                enc = rgb;\n"
    "            } else if (linterp == 2u) {\n"
    "                float3 p3 = lc_srgb_to_p3(rgb);\n"
    "                enc = clamp(float3(lc_enc_pin(p3.r), lc_enc_pin(p3.g), lc_enc_pin(p3.b)), 0.0f, 1.0f);\n"
    "            } else {\n"
    "                enc = clamp(float3(lc_enc_pin(rgb.r), lc_enc_pin(rgb.g), lc_enc_pin(rgb.b)), 0.0f, 1.0f);\n"
    "            }\n"
    "            float3 looked = lc_lut_sample(lbase, lsize, enc);\n"
    "            float3 working;\n"
    "            if (linterp == 1u) {\n"
    "                working = looked;\n"
    "            } else if (linterp == 2u) {\n"
    "                float3 p3 = float3(lc_dec_pin(looked.r), lc_dec_pin(looked.g), lc_dec_pin(looked.b));\n"
    "                working = lc_p3_to_srgb(p3);\n"
    "            } else {\n"
    "                working = float3(lc_dec_pin(looked.r), lc_dec_pin(looked.g), lc_dec_pin(looked.b));\n"
    "            }\n"
    "            float mixv = p.lut_strengths[lut_index];\n"
    "            rgb = rgb * (1.0f - mixv) + working * mixv;\n"
    "        }\n"
    "    }\n"
    "    if (p.color_op_count > 0u) {\n"
    "        rgb = lc_apply_color_ops(ops, stops, p.color_op_count, rgb);\n"
    "    }\n"
    "    if (p.has_mix != 0u) {\n"
    "        float3 proxy = clamp(float3(lc_enc(rgb.r), lc_enc(rgb.g), lc_enc(rgb.b)), 0.0f, 1.0f);\n"
    "        float mx = max(max(proxy.r, proxy.g), proxy.b);\n"
    "        float mn = min(min(proxy.r, proxy.g), proxy.b);\n"
    "        float chroma = mx - mn;\n"
    "        if (chroma > 1e-6f) {\n"
    "            float gate = lc_gate(chroma);\n"
    "            float hue = lc_hue_deg(proxy, chroma);\n"
    "            float lightness = (mx + mn) * 0.5f;\n"
    "            float saturation = lc_sat(chroma, lightness);\n"
    "            uint low = 0u; uint high = 0u; float t = 0.0f;\n"
    "            lc_band_pair(hue, low, high, t);\n"
    "            float upper = lc_smooth(t);\n"
    "            float lower_w = 1.0f - upper;\n"
    "            float hue_shift = (p.mix_bands[low * 3] * lower_w + p.mix_bands[high * 3] * upper) * gate;\n"
    "            float sat_shift = (p.mix_bands[low * 3 + 1] * lower_w + p.mix_bands[high * 3 + 1] * upper) * gate / 100.0f;\n"
    "            float light_shift = (p.mix_bands[low * 3 + 2] * lower_w + p.mix_bands[high * 3 + 2] * upper) * gate / 100.0f;\n"
    "            if (hue_shift != 0.0f || sat_shift != 0.0f || light_shift != 0.0f) {\n"
    "                float hue2 = lc_rem(hue + hue_shift, 360.0f);\n"
    "                float3 mapped = lc_hsl_to_rgb(hue2, lc_shift_bound(saturation, sat_shift), lc_shift_bound(lightness, light_shift));\n"
    "                rgb.r += lc_dec(mapped.r) - lc_dec(proxy.r);\n"
    "                rgb.g += lc_dec(mapped.g) - lc_dec(proxy.g);\n"
    "                rgb.b += lc_dec(mapped.b) - lc_dec(proxy.b);\n"
    "            }\n"
    "        }\n"
    "    }\n"
    "    if (p.has_split != 0u) {\n"
    "        float3 proxy = clamp(float3(lc_enc(rgb.r), lc_enc(rgb.g), lc_enc(rgb.b)), 0.0f, 1.0f);\n"
    "        float mx = max(max(proxy.r, proxy.g), proxy.b);\n"
    "        float mn = min(min(proxy.r, proxy.g), proxy.b);\n"
    "        float chroma = mx - mn;\n"
    "        if (chroma > 1e-6f) {\n"
    "            float hue = lc_hue_deg(proxy, chroma);\n"
    "            float d = lc_rem(hue - p.split_center, 360.0f);\n"
    "            float dist = min(d, 360.0f - d);\n"
    "            float hw;\n"
    "            if (dist <= p.split_width) hw = 1.0f;\n"
    "            else if (p.split_softness <= 0.0f || dist >= p.split_width + p.split_softness) hw = 0.0f;\n"
    "            else hw = 1.0f - lc_smooth((dist - p.split_width) / p.split_softness);\n"
    "            float weight = hw * lc_gate(chroma);\n"
    "            if (weight != 0.0f) {\n"
    "                float lightness = (mx + mn) * 0.5f;\n"
    "                float saturation = lc_sat(chroma, lightness);\n"
    "                float hue2 = lc_rem(hue + p.split_hue_shift * weight, 360.0f);\n"
    "                float sat2 = lc_shift_bound(saturation, p.split_saturation * weight);\n"
    "                float light2 = lc_shift_bound(lightness, p.split_lightness * weight);\n"
    "                float3 mapped = lc_hsl_to_rgb(hue2, sat2, light2);\n"
    "                rgb.r += lc_dec(mapped.r) - lc_dec(proxy.r);\n"
    "                rgb.g += lc_dec(mapped.g) - lc_dec(proxy.g);\n"
    "                rgb.b += lc_dec(mapped.b) - lc_dec(proxy.b);\n"
    "            }\n"
    "        }\n"
    "    }\n"
    "    if (p.has_grading != 0u) {\n"
    "        float3 proxy = clamp(float3(lc_enc(rgb.r), lc_enc(rgb.g), lc_enc(rgb.b)), 0.0f, 1.0f);\n"
    "        float mx = max(max(proxy.r, proxy.g), proxy.b);\n"
    "        float mn = min(min(proxy.r, proxy.g), proxy.b);\n"
    "        float chroma = mx - mn;\n"
    "        float lightness = (mx + mn) * 0.5f;\n"
    "        float saturation = lc_sat(chroma, lightness);\n"
    "        float hue = lc_hue_deg(proxy, max(chroma, 1e-6f));\n"
    "        float y = lc_luma(rgb.r, rgb.g, rgb.b);\n"
    "        float shift = p.grading_balance * 0.5f;\n"
    "        float halfw = 0.10f + 0.30f * p.grading_mix;\n"
    "        float low_center = 0.25f + shift;\n"
    "        float high_center = 0.75f + shift;\n"
    "        float shadow = 1.0f - lc_smooth((y - (low_center - halfw)) / (2.0f * halfw));\n"
    "        float highlight = lc_smooth((y - (high_center - halfw)) / (2.0f * halfw));\n"
    "        float midtone = max(1.0f - shadow - highlight, 0.0f);\n"
    "        float weights[4] = {1.0f, shadow, midtone, highlight};\n"
    "        float hue_delta = 0.0f; float sat_delta = 0.0f; float light_delta = 0.0f;\n"
    "        for (uint i = 0; i < 4; ++i) {\n"
    "            float w = weights[i];\n"
    "            if (w == 0.0f) continue;\n"
    "            hue_delta += p.grading_bands[i * 3] * w;\n"
    "            sat_delta += p.grading_bands[i * 3 + 1] * w;\n"
    "            light_delta += p.grading_bands[i * 3 + 2] * w;\n"
    "        }\n"
    "        float hue2 = lc_rem(hue + hue_delta, 360.0f);\n"
    "        float sat2 = lc_shift_bound(saturation, clamp(sat_delta, -1.0f, 1.0f));\n"
    "        float light2 = lc_shift_bound(lightness, clamp(light_delta, -1.0f, 1.0f));\n"
    "        float3 mapped = lc_hsl_to_rgb(hue2, sat2, light2);\n"
    "        float gate = lc_gate(chroma);\n"
    "        rgb.r += (lc_dec(mapped.r) - lc_dec(proxy.r)) * gate;\n"
    "        rgb.g += (lc_dec(mapped.g) - lc_dec(proxy.g)) * gate;\n"
    "        rgb.b += (lc_dec(mapped.b) - lc_dec(proxy.b)) * gate;\n"
    "    }\n"
    "    if (p.has_mono != 0u) {\n"
    "        float3 proxy = clamp(float3(lc_enc(rgb.r), lc_enc(rgb.g), lc_enc(rgb.b)), 0.0f, 1.0f);\n"
    "        float mx = max(max(proxy.r, proxy.g), proxy.b);\n"
    "        float mn = min(min(proxy.r, proxy.g), proxy.b);\n"
    "        float chroma = mx - mn;\n"
    "        float gray_code = lc_luma(proxy.r, proxy.g, proxy.b);\n"
    "        if (chroma <= 1e-6f) {\n"
    "            rgb = float3(lc_dec(gray_code));\n"
    "        } else {\n"
    "            float hue = lc_hue_deg(proxy, chroma);\n"
    "            uint low = 0u; uint high = 0u; float t = 0.0f;\n"
    "            lc_band_pair(hue, low, high, t);\n"
    "            float w = (p.mono_weights[low] * (1.0f - t) + p.mono_weights[high] * t) * lc_gate(chroma);\n"
    "            float code = w >= 0.0f ? gray_code + (1.0f - gray_code) * w : gray_code * (1.0f + w);\n"
    "            rgb = float3(lc_dec(clamp(code, 0.0f, 1.0f)));\n"
    "        }\n"
    "    }\n"
    "    if (p.local_count > 0u) {\n"
    "        float px_x = p.coord_ox + (float)gid.x + 0.5f;\n"
    "        float px_y = p.coord_oy + (float)gid.y + 0.5f;\n"
    "        float ly = lc_luma(rgb.r, rgb.g, rgb.b);\n"
    "        float total = 0.0f;\n"
    "        for (uint i = 0; i < p.local_count; ++i) {\n"
    "            LcrLocalRegion r = locals[i];\n"
    "            float w = r.kind == 0u ? lc_linear_weight(px_x, px_y, r.a_x, r.a_y, r.b_x, r.b_y)\n"
    "                : lc_radial_weight(px_x, px_y, r.a_x, r.a_y, r.b_x, r.b_y, r.feather);\n"
    "            if (w <= 0.0f) continue;\n"
    "            float e = r.ev;\n"
    "            if (r.highlights != 0.0f) e += 0.50f * r.highlights * lc_smooth_ab(0.45f, 0.80f, ly);\n"
    "            if (r.shadows != 0.0f) e += 0.55f * r.shadows * (1.0f - lc_smooth_ab(0.08f, 0.35f, ly));\n"
    "            total += w * e;\n"
    "        }\n"
    "        rgb *= exp2(total);\n"
    "    }\n"
    "    if (p.has_film_texture != 0u) {\n"
    "        float ty = lc_luma(rgb.r, rgb.g, rgb.b);\n"
    "        if (ty > 0.0f && ty < 1.0f) {\n"
    "            float t0 = ty + 0.45f * p.film_texture * ty * (1.0f - ty) * (2.0f * ty - 1.0f);\n"
    "            rgb *= t0 / ty;\n"
    "        }\n"
    "    }\n"
    "    }\n"
    "    dst.write(float4(rgb, px.a), gid);\n"
    "}\n";

static id<MTLComputePipelineState> LCGetColorPipeline(LCPreviewSession *session) {
    static void *assocKey = &assocKey;
    id<MTLComputePipelineState> pipe = objc_getAssociatedObject(session, assocKey);
    if (pipe != nil) return pipe;
    NSError *err = nil;
    NSString *src = [NSString stringWithUTF8String:kColorChainKernelSource];
    id<MTLLibrary> lib = [session.device newLibraryWithSource:src options:nil error:&err];
    if (lib == nil) { if (err != nil) fprintf(stderr, "lc_color lib: %s\n", [[err localizedDescription] UTF8String]); return nil; }
    id<MTLFunction> fn = [lib newFunctionWithName:@"lc_color_chain"];
    if (fn == nil) return nil;
    pipe = [session.device newComputePipelineStateWithFunction:fn error:&err];
    if (pipe == nil && err != nil) fprintf(stderr, "lc_color pipe: %s\n", [[err localizedDescription] UTF8String]);
    if (pipe != nil) objc_setAssociatedObject(session, assocKey, pipe, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    return pipe;
}

static const char *kNeighborhoodKernelSource =
    "#include <metal_stdlib>\n"
    "using namespace metal;\n"
    "struct LcrNeighborhoodParams {\n"
    "    uint width; uint height; uint has_denoise; float denoise; uint has_dehaze; float dehaze;\n"
    "    uint has_clarity; float clarity; uint has_texture; float texture; uint has_sharpen; float sharpen;\n"
    "};\n"
    "struct LcrNbBoxParams { uint width; uint height; uint radius; uint select; };\n"
    "struct LcrNbApplyParams { uint width; uint height; uint mode; float amount; };\n"
    "inline float nb_luma(float4 p) { return 0.2126f * p.r + 0.7152f * p.g + 0.0722f * p.b; }\n"
    "inline float nb_luma_safe(float4 p) { return p.a == 0.0f ? 0.0f : nb_luma(p); }\n"
    "inline float nb_smooth(float a, float b, float x) {\n"
    "    float t = clamp((x - a) / (b - a), 0.0f, 1.0f);\n"
    "    return t * t * (3.0f - 2.0f * t);\n"
    "}\n"
    "kernel void lc_nb_denoise(texture2d<float, access::read> src [[texture(0)]],\n"
    "                          texture2d<float, access::write> dst [[texture(1)]],\n"
    "                          uint2 gid [[thread_position_in_grid]]) {\n"
    "    uint w = src.get_width(); uint h = src.get_height();\n"
    "    if (gid.x >= w || gid.y >= h) return;\n"
    "    float4 center = src.read(gid);\n"
    "    if (center.a == 0.0f) { dst.write(float4(0.0f), gid); return; }\n"
    "    float base = nb_luma(center);\n"
    "    float3 sum = float3(0.0f);\n"
    "    float weight = 0.0f;\n"
    "    int r = 2;\n"
    "    for (int dy = -r; dy <= r; ++dy) {\n"
    "        int sy = (int)gid.y + dy;\n"
    "        if (sy < 0 || sy >= (int)h) continue;\n"
    "        for (int dx = -r; dx <= r; ++dx) {\n"
    "            int sx = (int)gid.x + dx;\n"
    "            if (sx < 0 || sx >= (int)w) continue;\n"
    "            float4 sample = src.read(uint2((uint)sx, (uint)sy));\n"
    "            if (sample.a == 0.0f) continue;\n"
    "            float ax = (float)dx / 3.0f; float ay = (float)dy / 3.0f;\n"
    "            float spatial = exp(-0.5f * ax * ax) * exp(-0.5f * ay * ay);\n"
    "            float diff = nb_luma(sample) - base;\n"
    "            float range = exp(-(diff * diff) / (2.0f * 0.05f * 0.05f));\n"
    "            float wgt = spatial * range;\n"
    "            sum += sample.rgb * wgt;\n"
    "            weight += wgt;\n"
    "        }\n"
    "    }\n"
    "    float3 rgb = weight > 0.0f ? sum / weight : center.rgb;\n"
    "    dst.write(float4(rgb, center.a), gid);\n"
    "}\n"
    "kernel void lc_nb_box_h(texture2d<float, access::read> src [[texture(0)]],\n"
    "                        texture2d<float, access::write> dst [[texture(1)]],\n"
    "                        constant LcrNbBoxParams &p [[buffer(0)]],\n"
    "                        uint2 gid [[thread_position_in_grid]]) {\n"
    "    if (gid.x >= p.width || gid.y >= p.height) return;\n"
    "    int x0 = max(0, (int)gid.x - (int)p.radius);\n"
    "    int x1 = min((int)p.width - 1, (int)gid.x + (int)p.radius);\n"
    "    float sum_v = 0.0f; float sum_w = 0.0f;\n"
    "    for (int x = x0; x <= x1; ++x) {\n"
    "        float4 px = src.read(uint2((uint)x, gid.y));\n"
    "        float v = p.select == 0u ? nb_luma(px) : min(px.r, min(px.g, px.b));\n"
    "        sum_v += v * px.a;\n"
    "        sum_w += px.a;\n"
    "    }\n"
    "    dst.write(float4(sum_v, sum_w, 0.0f, 0.0f), gid);\n"
    "}\n"
    "kernel void lc_nb_box_v(texture2d<float, access::read> hbuf [[texture(0)]],\n"
    "                        texture2d<float, access::write> dst [[texture(1)]],\n"
    "                        constant LcrNbBoxParams &p [[buffer(0)]],\n"
    "                        uint2 gid [[thread_position_in_grid]]) {\n"
    "    if (gid.x >= p.width || gid.y >= p.height) return;\n"
    "    int y0 = max(0, (int)gid.y - (int)p.radius);\n"
    "    int y1 = min((int)p.height - 1, (int)gid.y + (int)p.radius);\n"
    "    float sum_v = 0.0f; float sum_w = 0.0f;\n"
    "    for (int y = y0; y <= y1; ++y) {\n"
    "        float4 h = hbuf.read(uint2(gid.x, (uint)y));\n"
    "        sum_v += h.r; sum_w += h.g;\n"
    "    }\n"
    "    float mean = sum_w > 0.0f ? sum_v / sum_w : 0.0f;\n"
    "    dst.write(float4(mean, 0.0f, 0.0f, 0.0f), gid);\n"
    "}\n"
    "kernel void lc_nb_apply(texture2d<float, access::read> src [[texture(0)]],\n"
    "                        texture2d<float, access::read> aux_a [[texture(1)]],\n"
    "                        texture2d<float, access::read> aux_b [[texture(2)]],\n"
    "                        texture2d<float, access::write> dst [[texture(3)]],\n"
    "                        constant LcrNbApplyParams &p [[buffer(0)]],\n"
    "                        uint2 gid [[thread_position_in_grid]]) {\n"
    "    if (gid.x >= p.width || gid.y >= p.height) return;\n"
    "    float4 px = src.read(gid);\n"
    "    if (px.a == 0.0f) { dst.write(float4(0.0f), gid); return; }\n"
    "    float3 rgb = px.rgb;\n"
    "    if (p.mode == 0u) {\n"
    "        float veil = aux_a.read(gid).r;\n"
    "        float y = nb_luma(px);\n"
    "        float coeff = 0.32f * p.amount * nb_smooth(0.08f, 0.55f, veil)\n"
    "            * nb_smooth(0.02f, 0.12f, y) * (1.0f - nb_smooth(0.78f, 0.98f, y));\n"
    "        rgb = px.rgb + coeff * (px.rgb - 1.0f);\n"
    "    } else if (p.mode == 1u) {\n"
    "        float fine = aux_a.read(gid).r;\n"
    "        float coarse = aux_b.read(gid).r;\n"
    "        float y = nb_luma(px);\n"
    "        float delta = p.amount * 0.60f * nb_smooth(0.08f, 0.22f, y)\n"
    "            * (1.0f - nb_smooth(0.65f, 0.90f, y)) * (fine - coarse);\n"
    "        rgb = px.rgb + delta;\n"
    "    } else {\n"
    "        float fine = aux_a.read(gid).r;\n"
    "        float delta = 0.45f * p.amount * (nb_luma(px) - fine);\n"
    "        rgb = px.rgb + delta;\n"
    "    }\n"
    "    dst.write(float4(rgb, px.a), gid);\n"
    "}\n"
    "kernel void lc_nb_sharpen(texture2d<float, access::read> src [[texture(0)]],\n"
    "                          texture2d<float, access::write> dst [[texture(1)]],\n"
    "                          constant LcrNbApplyParams &p [[buffer(0)]],\n"
    "                          uint2 gid [[thread_position_in_grid]]) {\n"
    "    uint w = src.get_width(); uint h = src.get_height();\n"
    "    if (gid.x >= w || gid.y >= h) return;\n"
    "    float4 px = src.read(gid);\n"
    "    if (px.a == 0.0f) { dst.write(float4(0.0f), gid); return; }\n"
    "    float base = nb_luma(px);\n"
    "    float blur = 0.0f; float weight = 0.0f;\n"
    "    for (int dy = -1; dy <= 1; ++dy) {\n"
    "        int sy = (int)gid.y + dy;\n"
    "        if (sy < 0 || sy >= (int)h) continue;\n"
    "        for (int dx = -1; dx <= 1; ++dx) {\n"
    "            int sx = (int)gid.x + dx;\n"
    "            if (sx < 0 || sx >= (int)w) continue;\n"
    "            float wgt = (dx == 0 && dy == 0) ? 4.0f : ((dx == 0 || dy == 0) ? 2.0f : 1.0f);\n"
    "            float4 s = src.read(uint2((uint)sx, (uint)sy));\n"
    "            blur += wgt * nb_luma_safe(s);\n"
    "            weight += wgt;\n"
    "        }\n"
    "    }\n"
    "    blur /= weight;\n"
    "    float high = base - blur;\n"
    "    float shrunk = fabs(high) <= 0.008f ? 0.0f : high - sign(high) * 0.008f;\n"
    "    float capped = clamp(shrunk, -0.2f, 0.2f);\n"
    "    float delta = p.amount * capped;\n"
    "    float scale = base > 1e-6f ? (base + delta) / base : 1.0f;\n"
    "    dst.write(float4(px.rgb * scale, px.a), gid);\n"
    "}\n";

static id<MTLComputePipelineState> LCGetNeighborhoodPipeline(LCPreviewSession *session, NSString *name) {
    static void *assocKey = &assocKey;
    NSMutableDictionary *cache = objc_getAssociatedObject(session, assocKey);
    if (cache == nil) {
        cache = [NSMutableDictionary dictionary];
        objc_setAssociatedObject(session, assocKey, cache, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    }
    id<MTLComputePipelineState> pipe = cache[name];
    if (pipe != nil) return pipe;
    static const char *libKey = "";
    id<MTLLibrary> lib = objc_getAssociatedObject(session, &libKey);
    if (lib == nil) {
        NSError *err = nil;
        NSString *src = [NSString stringWithUTF8String:kNeighborhoodKernelSource];
        lib = [session.device newLibraryWithSource:src options:nil error:&err];
        if (lib == nil) {
            if (err != nil) fprintf(stderr, "lc_nb lib: %s\\n", [[err localizedDescription] UTF8String]);
            return nil;
        }
        objc_setAssociatedObject(session, &libKey, lib, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    }
    id<MTLFunction> fn = [lib newFunctionWithName:name];
    if (fn == nil) return nil;
    NSError *err = nil;
    pipe = [session.device newComputePipelineStateWithFunction:fn error:&err];
    if (pipe == nil) {
        if (err != nil) fprintf(stderr, "lc_nb pipe %s: %s\\n", [name UTF8String], [[err localizedDescription] UTF8String]);
        return nil;
    }
    cache[name] = pipe;
    return pipe;
}

static id<MTLTexture> LCMakeFloatTexture(id<MTLDevice> device, uint32_t w, uint32_t h) {
    MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA32Float
                                                                                  width:w height:h mipmapped:NO];
    td.usage = MTLTextureUsageShaderRead | MTLTextureUsageShaderWrite;
    td.storageMode = LCTextureStorageMode(device);
    return [device newTextureWithDescriptor:td];
}

static int LCNeighborhoodEncode(id<MTLCommandBuffer> cb, id<MTLComputePipelineState> pipe,
                                id<MTLTexture> t0, id<MTLTexture> t1, id<MTLTexture> t2, id<MTLTexture> t3,
                                const void *params, size_t paramsLen, uint32_t w, uint32_t h) {
    id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
    if (enc == nil) return LC_PM_RENDER_FAIL;
    [enc setComputePipelineState:pipe];
    if (t0 != nil) [enc setTexture:t0 atIndex:0];
    if (t1 != nil) [enc setTexture:t1 atIndex:1];
    if (t2 != nil) [enc setTexture:t2 atIndex:2];
    if (t3 != nil) [enc setTexture:t3 atIndex:3];
    if (params != NULL) [enc setBytes:params length:paramsLen atIndex:0];
    LCDispatch2D(enc, w, h);
    [enc endEncoding];
    return LC_PM_OK;
}

/// 在一个纹理上按固定顺序执行活跃邻域阶段（降噪→去雾→清晰度→纹理→锐化），返回新纹理。
int lc_preview_neighborhood_chain(void *session_handle, void *src_tex_handle, const LcrNeighborhoodParams *params,
                                  void **out_tex_handle) {
    if (session_handle == NULL || src_tex_handle == NULL || params == NULL || out_tex_handle == NULL) {
        return LC_PM_BAD_ARG;
    }
    @autoreleasepool {
        LCPreviewSession *session = (__bridge LCPreviewSession *)session_handle;
        LCPreviewTextureBox *srcBox = (__bridge LCPreviewTextureBox *)src_tex_handle;
        id<MTLTexture> srcTex = srcBox.texture;
        if (srcTex == nil) return LC_PM_BAD_ARG;
        uint32_t w = (uint32_t)srcTex.width;
        uint32_t h = (uint32_t)srcTex.height;
        if ((params->has_denoise | params->has_dehaze | params->has_clarity | params->has_texture | params->has_sharpen) == 0) {
            return LC_PM_BAD_ARG;
        }
        id<MTLTexture> bufA = LCMakeFloatTexture(session.device, w, h);
        id<MTLTexture> bufB = LCMakeFloatTexture(session.device, w, h);
        if (bufA == nil || bufB == nil) return LC_PM_TEXTURE_FAIL;
        id<MTLCommandBuffer> cb = [session.queue commandBuffer];
        if (cb == nil) return LC_PM_RENDER_FAIL;
        id<MTLTexture> cur = srcTex;
        int pong = 0;
        int rc = LC_PM_OK;
        #define NB_NEXT() ((pong == 0) ? bufA : bufB)
        #define NB_SWAP() (pong ^= 1)
        if (params->has_denoise != 0u) {
            id<MTLComputePipelineState> pipe = LCGetNeighborhoodPipeline(session, @"lc_nb_denoise");
            if (pipe == nil) return LC_PM_PIPELINE_FAIL;
            id<MTLTexture> next = NB_NEXT();
            rc = LCNeighborhoodEncode(cb, pipe, cur, next, nil, nil, NULL, 0, w, h);
            if (rc != LC_PM_OK) return rc;
            cur = next; NB_SWAP();
        }
        if (params->has_dehaze != 0u) {
            id<MTLComputePipelineState> boxh = LCGetNeighborhoodPipeline(session, @"lc_nb_box_h");
            id<MTLComputePipelineState> boxv = LCGetNeighborhoodPipeline(session, @"lc_nb_box_v");
            id<MTLComputePipelineState> apply = LCGetNeighborhoodPipeline(session, @"lc_nb_apply");
            if (boxh == nil || boxv == nil || apply == nil) return LC_PM_PIPELINE_FAIL;
            id<MTLTexture> hTex = LCMakeFloatTexture(session.device, w, h);
            id<MTLTexture> meanA = LCMakeFloatTexture(session.device, w, h);
            if (hTex == nil || meanA == nil) return LC_PM_TEXTURE_FAIL;
            LcrNbBoxParams box = {w, h, 32u, 1u};
            rc = LCNeighborhoodEncode(cb, boxh, cur, hTex, nil, nil, &box, sizeof(box), w, h);
            if (rc != LC_PM_OK) return rc;
            rc = LCNeighborhoodEncode(cb, boxv, hTex, meanA, nil, nil, &box, sizeof(box), w, h);
            if (rc != LC_PM_OK) return rc;
            id<MTLTexture> next = NB_NEXT();
            LcrNbApplyParams ap = {w, h, 0u, params->dehaze};
            rc = LCNeighborhoodEncode(cb, apply, cur, meanA, meanA, next, &ap, sizeof(ap), w, h);
            if (rc != LC_PM_OK) return rc;
            cur = next; NB_SWAP();
        }
        if (params->has_clarity != 0u) {
            id<MTLComputePipelineState> boxh = LCGetNeighborhoodPipeline(session, @"lc_nb_box_h");
            id<MTLComputePipelineState> boxv = LCGetNeighborhoodPipeline(session, @"lc_nb_box_v");
            id<MTLComputePipelineState> apply = LCGetNeighborhoodPipeline(session, @"lc_nb_apply");
            if (boxh == nil || boxv == nil || apply == nil) return LC_PM_PIPELINE_FAIL;
            id<MTLTexture> hTex = LCMakeFloatTexture(session.device, w, h);
            id<MTLTexture> fine = LCMakeFloatTexture(session.device, w, h);
            id<MTLTexture> coarse = LCMakeFloatTexture(session.device, w, h);
            if (hTex == nil || fine == nil || coarse == nil) return LC_PM_TEXTURE_FAIL;
            LcrNbBoxParams box2 = {w, h, 2u, 0u};
            rc = LCNeighborhoodEncode(cb, boxh, cur, hTex, nil, nil, &box2, sizeof(box2), w, h);
            if (rc != LC_PM_OK) return rc;
            rc = LCNeighborhoodEncode(cb, boxv, hTex, fine, nil, nil, &box2, sizeof(box2), w, h);
            if (rc != LC_PM_OK) return rc;
            LcrNbBoxParams box12 = {w, h, 12u, 0u};
            rc = LCNeighborhoodEncode(cb, boxh, cur, hTex, nil, nil, &box12, sizeof(box12), w, h);
            if (rc != LC_PM_OK) return rc;
            rc = LCNeighborhoodEncode(cb, boxv, hTex, coarse, nil, nil, &box12, sizeof(box12), w, h);
            if (rc != LC_PM_OK) return rc;
            id<MTLTexture> next = NB_NEXT();
            LcrNbApplyParams ap = {w, h, 1u, params->clarity};
            rc = LCNeighborhoodEncode(cb, apply, cur, fine, coarse, next, &ap, sizeof(ap), w, h);
            if (rc != LC_PM_OK) return rc;
            cur = next; NB_SWAP();
        }
        if (params->has_texture != 0u) {
            id<MTLComputePipelineState> boxh = LCGetNeighborhoodPipeline(session, @"lc_nb_box_h");
            id<MTLComputePipelineState> boxv = LCGetNeighborhoodPipeline(session, @"lc_nb_box_v");
            id<MTLComputePipelineState> apply = LCGetNeighborhoodPipeline(session, @"lc_nb_apply");
            if (boxh == nil || boxv == nil || apply == nil) return LC_PM_PIPELINE_FAIL;
            id<MTLTexture> hTex = LCMakeFloatTexture(session.device, w, h);
            id<MTLTexture> fine = LCMakeFloatTexture(session.device, w, h);
            if (hTex == nil || fine == nil) return LC_PM_TEXTURE_FAIL;
            LcrNbBoxParams box2 = {w, h, 2u, 0u};
            rc = LCNeighborhoodEncode(cb, boxh, cur, hTex, nil, nil, &box2, sizeof(box2), w, h);
            if (rc != LC_PM_OK) return rc;
            rc = LCNeighborhoodEncode(cb, boxv, hTex, fine, nil, nil, &box2, sizeof(box2), w, h);
            if (rc != LC_PM_OK) return rc;
            id<MTLTexture> next = NB_NEXT();
            LcrNbApplyParams ap = {w, h, 2u, params->texture};
            rc = LCNeighborhoodEncode(cb, apply, cur, fine, fine, next, &ap, sizeof(ap), w, h);
            if (rc != LC_PM_OK) return rc;
            cur = next; NB_SWAP();
        }
        if (params->has_sharpen != 0u) {
            id<MTLComputePipelineState> pipe = LCGetNeighborhoodPipeline(session, @"lc_nb_sharpen");
            if (pipe == nil) return LC_PM_PIPELINE_FAIL;
            id<MTLTexture> next = NB_NEXT();
            LcrNbApplyParams ap = {w, h, 0u, params->sharpen};
            rc = LCNeighborhoodEncode(cb, pipe, cur, next, nil, nil, &ap, sizeof(ap), w, h);
            if (rc != LC_PM_OK) return rc;
            cur = next; NB_SWAP();
        }
        #undef NB_NEXT
        #undef NB_SWAP
        [cb commit];
        [cb waitUntilCompleted];
        if (cb.status != MTLCommandBufferStatusCompleted) {
            if (cb.error != nil) fprintf(stderr, "lc_nb cb: %s\n", [[cb.error localizedDescription] UTF8String]);
            return LC_PM_RENDER_FAIL;
        }
        LCPreviewTextureBox *box = [[LCPreviewTextureBox alloc] init];
        box.texture = cur;
        box.width = w;
        box.height = h;
        box.isFloat = YES;
        *out_tex_handle = (__bridge_retained void *)box;
        return LC_PM_OK;
    }
}

static const char *kScaleKernelSource =
    "#include <metal_stdlib>\n"
    "using namespace metal;\n"
    "struct LcrScaleParams { uint src_x; uint src_y; uint src_w; uint src_h; uint dst_w; uint dst_h; };\n"
    "kernel void lc_area_scale(texture2d<float, access::read> src [[texture(0)]],\n"
    "                          texture2d<float, access::write> dst [[texture(1)]],\n"
    "                          constant LcrScaleParams &p [[buffer(0)]],\n"
    "                          uint2 gid [[thread_position_in_grid]]) {\n"
    "    if (gid.x >= p.dst_w || gid.y >= p.dst_h) return;\n"
    "    float sw = (float)p.src_w; float sh = (float)p.src_h;\n"
    "    float dw = (float)p.dst_w; float dh = (float)p.dst_h;\n"
    "    float u0 = (float)gid.x * sw / dw;\n"
    "    float u1 = (float)(gid.x + 1u) * sw / dw;\n"
    "    float v0 = (float)gid.y * sh / dh;\n"
    "    float v1 = (float)(gid.y + 1u) * sh / dh;\n"
    "    float xlen = u1 - u0; float ylen = v1 - v0;\n"
    "    int xlo = min(max((int)floor(u0), 0), (int)p.src_w - 1);\n"
    "    int xhi = min(max((int)ceil(u1), xlo + 1), (int)p.src_w);\n"
    "    int ylo = min(max((int)floor(v0), 0), (int)p.src_h - 1);\n"
    "    int yhi = min(max((int)ceil(v1), ylo + 1), (int)p.src_h);\n"
    "    float3 sum = float3(0.0f); float pa = 0.0f;\n"
    "    for (int sy = ylo; sy < yhi; ++sy) {\n"
    "        float a0 = max(v0, (float)sy);\n"
    "        float a1 = min(v1, (float)(sy + 1));\n"
    "        float wy = max(a1 - a0, 0.0f) / ylen;\n"
    "        for (int sx = xlo; sx < xhi; ++sx) {\n"
    "            float b0 = max(u0, (float)sx);\n"
    "            float b1 = min(u1, (float)(sx + 1));\n"
    "            float wx = max(b1 - b0, 0.0f) / xlen;\n"
    "            float w = wx * wy;\n"
    "            float4 px = src.read(uint2(p.src_x + (uint)sx, p.src_y + (uint)sy));\n"
    "            float a = px.a;\n"
    "            sum += px.rgb * a * w;\n"
    "            pa += a * w;\n"
    "        }\n"
    "    }\n"
    "    if (pa == 0.0f) { dst.write(float4(0.0f), gid); return; }\n"
    "    dst.write(float4(sum / pa, pa), gid);\n"
    "}\n";

static id<MTLComputePipelineState> LCGetScalePipeline(LCPreviewSession *session) {
    static void *assocKey = &assocKey;
    id<MTLComputePipelineState> pipe = objc_getAssociatedObject(session, assocKey);
    if (pipe != nil) return pipe;
    NSError *err = nil;
    NSString *src = [NSString stringWithUTF8String:kScaleKernelSource];
    id<MTLLibrary> lib = [session.device newLibraryWithSource:src options:nil error:&err];
    if (lib == nil) {
        if (err != nil) fprintf(stderr, "lc_scale lib: %s\\n", [[err localizedDescription] UTF8String]);
        return nil;
    }
    id<MTLFunction> fn = [lib newFunctionWithName:@"lc_area_scale"];
    if (fn == nil) return nil;
    pipe = [session.device newComputePipelineStateWithFunction:fn error:&err];
    if (pipe == nil) {
        if (err != nil) fprintf(stderr, "lc_scale pipe: %s\\n", [[err localizedDescription] UTF8String]);
        return nil;
    }
    objc_setAssociatedObject(session, assocKey, pipe, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    return pipe;
}

/// 在浮点纹理上按源窗口做面积加权缩放（预乘 alpha，与 core `scale_window` 同权口径）。
int lc_preview_area_scale(void *session_handle, void *src_tex_handle, const LcrScaleParams *params,
                          void **out_tex_handle) {
    if (session_handle == NULL || src_tex_handle == NULL || params == NULL || out_tex_handle == NULL) {
        return LC_PM_BAD_ARG;
    }
    if (params->src_w == 0 || params->src_h == 0 || params->dst_w == 0 || params->dst_h == 0) {
        return LC_PM_BAD_ARG;
    }
    @autoreleasepool {
        LCPreviewSession *session = (__bridge LCPreviewSession *)session_handle;
        LCPreviewTextureBox *srcBox = (__bridge LCPreviewTextureBox *)src_tex_handle;
        id<MTLTexture> srcTex = srcBox.texture;
        if (srcTex == nil) return LC_PM_BAD_ARG;
        if ((uint64_t)params->src_x + params->src_w > srcTex.width
            || (uint64_t)params->src_y + params->src_h > srcTex.height) {
            return LC_PM_BAD_ARG;
        }
        id<MTLComputePipelineState> pipe = LCGetScalePipeline(session);
        if (pipe == nil) return LC_PM_PIPELINE_FAIL;
        id<MTLTexture> dstTex = LCMakeFloatTexture(session.device, params->dst_w, params->dst_h);
        if (dstTex == nil) return LC_PM_TEXTURE_FAIL;
        id<MTLCommandBuffer> cb = [session.queue commandBuffer];
        if (cb == nil) return LC_PM_RENDER_FAIL;
        id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
        if (enc == nil) return LC_PM_RENDER_FAIL;
        [enc setComputePipelineState:pipe];
        [enc setTexture:srcTex atIndex:0];
        [enc setTexture:dstTex atIndex:1];
        [enc setBytes:params length:sizeof(LcrScaleParams) atIndex:0];
        LCDispatch2D(enc, params->dst_w, params->dst_h);
        [enc endEncoding];
        [cb commit];
        [cb waitUntilCompleted];
        if (cb.status != MTLCommandBufferStatusCompleted) {
            if (cb.error != nil) fprintf(stderr, "lc_scale cb: %s\\n", [[cb.error localizedDescription] UTF8String]);
            return LC_PM_RENDER_FAIL;
        }
        LCPreviewTextureBox *box = [[LCPreviewTextureBox alloc] init];
        box.texture = dstTex;
        box.width = params->dst_w;
        box.height = params->dst_h;
        box.isFloat = YES;
        *out_tex_handle = (__bridge_retained void *)box;
        return LC_PM_OK;
    }
}

static const char *kSampleKernelSource =
    "#include <metal_stdlib>\n"
    "using namespace metal;\n"
    "struct LcrSampleParams { uint x; uint y; uint width; uint height; uint stride; uint slots; };\n"
    "kernel void lc_preview_sample(texture2d<float, access::read> src [[texture(0)]],\n"
    "                              device float4 *out [[buffer(0)]],\n"
    "                              constant LcrSampleParams &p [[buffer(1)]],\n"
    "                              uint2 gid [[thread_position_in_grid]]) {\n"
    "    if (gid.x >= p.width || gid.y >= p.height) return;\n"
    "    uint idx = gid.y * p.width + gid.x;\n"
    "    if (idx % p.stride != 0u) return;\n"
    "    uint slot = idx / p.stride;\n"
    "    if (slot >= p.slots) return;\n"
    "    out[slot] = src.read(uint2(p.x + gid.x, p.y + gid.y));\n"
    "}\n";

static id<MTLComputePipelineState> LCGetSamplePipeline(LCPreviewSession *session) {
    static void *assocKey = &assocKey;
    id<MTLComputePipelineState> pipe = objc_getAssociatedObject(session, assocKey);
    if (pipe != nil) return pipe;
    NSError *err = nil;
    NSString *src = [NSString stringWithUTF8String:kSampleKernelSource];
    id<MTLLibrary> lib = [session.device newLibraryWithSource:src options:nil error:&err];
    if (lib == nil) {
        if (err != nil) fprintf(stderr, "lc_sample lib: %s\\n", [[err localizedDescription] UTF8String]);
        return nil;
    }
    id<MTLFunction> fn = [lib newFunctionWithName:@"lc_preview_sample"];
    if (fn == nil) return nil;
    pipe = [session.device newComputePipelineStateWithFunction:fn error:&err];
    if (pipe == nil) {
        if (err != nil) fprintf(stderr, "lc_sample pipe: %s\\n", [[err localizedDescription] UTF8String]);
        return nil;
    }
    objc_setAssociatedObject(session, assocKey, pipe, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    return pipe;
}

/// 按与 core `accumulate_with_limit` 相同的步长抽出有界像素样本（每 4 个 f32 一个样本）。
int lc_preview_sample_pixels(void *session_handle, void *tex_handle, uint32_t rx, uint32_t ry,
                             uint32_t rw, uint32_t rh, uint32_t limit,
                             float *out, uint32_t out_len, uint32_t *out_slots) {
    if (session_handle == NULL || tex_handle == NULL || out == NULL || out_slots == NULL || limit == 0) {
        return LC_PM_BAD_ARG;
    }
    @autoreleasepool {
        LCPreviewSession *session = (__bridge LCPreviewSession *)session_handle;
        LCPreviewTextureBox *box = (__bridge LCPreviewTextureBox *)tex_handle;
        id<MTLTexture> tex = box.texture;
        if (tex == nil) return LC_PM_BAD_ARG;
        if (rw == 0 || rh == 0 || (uint64_t)rx + rw > box.width || (uint64_t)ry + rh > box.height) {
            return LC_PM_BAD_ARG;
        }
        uint32_t w = rw;
        uint32_t h = rh;
        uint64_t pixels = (uint64_t)w * (uint64_t)h;
        uint64_t stride = pixels / (uint64_t)limit + 1u;
        if (stride < 1u) stride = 1u;
        uint64_t slots64 = (pixels + stride - 1u) / stride;
        if (slots64 == 0 || slots64 > 0xffffffffu) return LC_PM_BAD_ARG;
        uint32_t slots = (uint32_t)slots64;
        *out_slots = slots;
        if ((uint64_t)out_len < (uint64_t)slots * 4u) return LC_PM_BAD_ARG;
        id<MTLComputePipelineState> pipe = LCGetSamplePipeline(session);
        if (pipe == nil) return LC_PM_PIPELINE_FAIL;
        size_t bytes = (size_t)slots * sizeof(float) * 4u;
        id<MTLBuffer> buf = [session.device newBufferWithLength:bytes options:MTLResourceStorageModeShared];
        if (buf == nil) return LC_PM_TEXTURE_FAIL;
        id<MTLCommandBuffer> cb = [session.queue commandBuffer];
        if (cb == nil) return LC_PM_RENDER_FAIL;
        id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
        if (enc == nil) return LC_PM_RENDER_FAIL;
        LcrSampleParams params = {rx, ry, w, h, (uint32_t)stride, slots};
        [enc setComputePipelineState:pipe];
        [enc setTexture:tex atIndex:0];
        [enc setBuffer:buf offset:0 atIndex:0];
        [enc setBytes:&params length:sizeof(params) atIndex:1];
        LCDispatch2D(enc, w, h);
        [enc endEncoding];
        [cb commit];
        [cb waitUntilCompleted];
        if (cb.status != MTLCommandBufferStatusCompleted) {
            if (cb.error != nil) fprintf(stderr, "lc_sample cb: %s\\n", [[cb.error localizedDescription] UTF8String]);
            return LC_PM_RENDER_FAIL;
        }
        memcpy(out, buf.contents, bytes);
        return LC_PM_OK;
    }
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
        // 只在参数真正变化时写属性：重复写入相同的 scale/白平衡/旋钮会让 CIRAWFilter
        // 缓存失效，拖曝光时无法复用中间结果（实测改 EV 复用滤镜约 1–2 ms）。
        BOOL first = !box.hasApplied;
        if (first || box.appliedExposure != params->exposure) {
            filter.exposure = params->exposure;
            box.appliedExposure = params->exposure;
        }
        if (first || box.appliedTemperature != params->neutral_temperature) {
            filter.neutralTemperature = params->neutral_temperature;
            box.appliedTemperature = params->neutral_temperature;
        }
        if (first || box.appliedTint != params->neutral_tint) {
            filter.neutralTint = params->neutral_tint;
            box.appliedTint = params->neutral_tint;
        }
        if (first || box.appliedScale != params->scale) {
            filter.scaleFactor = params->scale;
            box.appliedScale = params->scale;
        }
        if (params->orientation >= 1 && params->orientation <= 8 && (first || box.appliedOrientation != params->orientation)) {
            filter.orientation = (CGImagePropertyOrientation)params->orientation;
            box.appliedOrientation = params->orientation;
        }
        if (params->has_develop != 0) {
            BOOL firstDevelop = !box.hasAppliedDevelop;
            if (@available(macOS 26.0, *)) {
                if (filter.isHighlightRecoverySupported && (firstDevelop || box.appliedHighlightRecovery != params->highlight_recovery)) {
                    filter.highlightRecoveryEnabled = params->highlight_recovery != 0;
                    box.appliedHighlightRecovery = params->highlight_recovery;
                }
            }
            if (filter.isLuminanceNoiseReductionSupported && (firstDevelop || box.appliedLuminanceDenoise != params->luminance_denoise)) {
                filter.luminanceNoiseReductionAmount = params->luminance_denoise;
                box.appliedLuminanceDenoise = params->luminance_denoise;
            }
            if (filter.isColorNoiseReductionSupported && (firstDevelop || box.appliedColorDenoise != params->color_denoise)) {
                filter.colorNoiseReductionAmount = params->color_denoise;
                box.appliedColorDenoise = params->color_denoise;
            }
            if (filter.isSharpnessSupported && (firstDevelop || box.appliedSharpness != params->sharpness)) {
                filter.sharpnessAmount = params->sharpness;
                box.appliedSharpness = params->sharpness;
            }
            if (filter.isLensCorrectionSupported && (firstDevelop || box.appliedLensCorrection != params->lens_correction)) {
                filter.lensCorrectionEnabled = params->lens_correction != 0;
                box.appliedLensCorrection = params->lens_correction;
            }
            box.hasAppliedDevelop = YES;
        }
        box.hasApplied = YES;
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
        td.storageMode = LCTextureStorageMode(session.device);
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
        td.storageMode = LCTextureStorageMode(session.device);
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
    int sync_rc = LCSyncTextureForCPURead(box.texture);
    if (sync_rc != LC_PM_OK) return sync_rc;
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
        LCDispatch2D(enc, box.width, box.height);
        [enc endEncoding];
        [cb commit];
        [cb waitUntilCompleted];
        if (cb.status != MTLCommandBufferStatusCompleted) return LC_PM_RENDER_FAIL;
        memcpy(out, buffer.contents, length);
        return LC_PM_OK;
    }
}

/// 按 GPU 颜色链对源纹理求值并输出到新的 rgba32Float 纹理（同设备/队列）。
int lc_preview_color_chain(void *session_handle, void *src_tex_handle, const LcrColorParams *params,
                           const float *luts, const LcrLocalRegion *locals, uint32_t local_count,
                           const float *lut_samples, uint32_t lut_total,
                           const LcrColorOp *color_ops, uint32_t color_op_count,
                           const float *stops, uint32_t stop_count,
                           uint32_t dst_width, uint32_t dst_height, void **out_tex_handle) {
    if (session_handle == NULL || src_tex_handle == NULL || params == NULL || luts == NULL || out_tex_handle == NULL) {
        return LC_PM_BAD_ARG;
    }
    (void)stop_count;
    if (dst_width == 0 || dst_height == 0) return LC_PM_BAD_ARG;
    @autoreleasepool {
        LCPreviewSession *session = (__bridge LCPreviewSession *)session_handle;
        LCPreviewTextureBox *srcBox = (__bridge LCPreviewTextureBox *)src_tex_handle;
        id<MTLTexture> srcTex = srcBox.texture;
        if (srcTex == nil) return LC_PM_BAD_ARG;
        uint32_t src_w = (uint32_t)srcTex.width;
        uint32_t src_h = (uint32_t)srcTex.height;
        if ((uint64_t)params->src_x + dst_width > src_w || (uint64_t)params->src_y + dst_height > src_h) {
            return LC_PM_BAD_ARG;
        }
        id<MTLComputePipelineState> pipe = LCGetColorPipeline(session);
        if (pipe == nil) return LC_PM_PIPELINE_FAIL;
        MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA32Float
                                                                                      width:dst_width height:dst_height mipmapped:NO];
        td.usage = MTLTextureUsageShaderRead | MTLTextureUsageShaderWrite;
        td.storageMode = LCTextureStorageMode(session.device);
        id<MTLTexture> dstTex = [session.device newTextureWithDescriptor:td];
        if (dstTex == nil) return LC_PM_TEXTURE_FAIL;
        id<MTLCommandBuffer> cb = [session.queue commandBuffer];
        if (cb == nil) return LC_PM_RENDER_FAIL;
        id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
        if (enc == nil) return LC_PM_RENDER_FAIL;
        [enc setComputePipelineState:pipe];
        [enc setTexture:srcTex atIndex:0];
        [enc setTexture:dstTex atIndex:1];
        [enc setBytes:params length:sizeof(LcrColorParams) atIndex:0];
        id<MTLBuffer> lutBuf = [session.device newBufferWithBytes:luts
                                                          length:(sizeof(float) * 4097u * 5u)
                                                         options:MTLResourceStorageModeShared];
        if (lutBuf == nil) return LC_PM_TEXTURE_FAIL;
        [enc setBuffer:lutBuf offset:0 atIndex:1];
        size_t lutBytes = 16;
        if (params->lut_count > 0u && lut_total > 0 && lut_samples != NULL) {
            lutBytes = sizeof(float) * (size_t)lut_total;
        }
        id<MTLBuffer> lut3dBuf = nil;
        if (lutBytes > 16) {
            lut3dBuf = [session.device newBufferWithBytes:lut_samples length:lutBytes options:MTLResourceStorageModeShared];
        } else {
            lut3dBuf = [session.device newBufferWithLength:16 options:MTLResourceStorageModeShared];
        }
        if (lut3dBuf == nil) return LC_PM_TEXTURE_FAIL;
        [enc setBuffer:lut3dBuf offset:0 atIndex:3];
        id<MTLBuffer> localBuf = nil;
        if (local_count > 0 && locals != NULL) {
            localBuf = [session.device newBufferWithBytes:locals
                                                   length:(sizeof(LcrLocalRegion) * local_count)
                                                  options:MTLResourceStorageModeShared];
            if (localBuf == nil) return LC_PM_TEXTURE_FAIL;
            [enc setBuffer:localBuf offset:0 atIndex:2];
        }
        id<MTLBuffer> opBuf = nil;
        if (color_op_count > 0 && color_ops != NULL) {
            opBuf = [session.device newBufferWithBytes:color_ops
                                                length:(sizeof(LcrColorOp) * color_op_count)
                                               options:MTLResourceStorageModeShared];
            if (opBuf == nil) return LC_PM_TEXTURE_FAIL;
            [enc setBuffer:opBuf offset:0 atIndex:4];
        }
        id<MTLBuffer> stopBuf = nil;
        if (stop_count > 0 && stops != NULL) {
            stopBuf = [session.device newBufferWithBytes:stops
                                                  length:(sizeof(float) * stop_count)
                                                 options:MTLResourceStorageModeShared];
            if (stopBuf == nil) return LC_PM_TEXTURE_FAIL;
            [enc setBuffer:stopBuf offset:0 atIndex:5];
        }
        LCDispatch2D(enc, dst_width, dst_height);
        [enc endEncoding];
        [cb commit];
        [cb waitUntilCompleted];
        if (cb.status != MTLCommandBufferStatusCompleted) {
            if (cb.error != nil) fprintf(stderr, "lc_color cb: %s\n", [[cb.error localizedDescription] UTF8String]);
            return LC_PM_RENDER_FAIL;
        }
        LCPreviewTextureBox *box = [[LCPreviewTextureBox alloc] init];
        box.texture = dstTex;
        box.width = dst_width;
        box.height = dst_height;
        box.isFloat = YES;
        *out_tex_handle = (__bridge_retained void *)box;
        return LC_PM_OK;
    }
}

static const char *kGlowKernelSource =
    "#include <metal_stdlib>\n"
    "using namespace metal;\n"
    "struct LcrGlowFieldParams { uint width; uint height; };\n"
    "struct LcrGlowBlurParams { uint width; uint height; uint radius; uint horizontal; };\n"
    "struct LcrGlowApplyParams { uint width; uint height; float strength; };\n"
    "inline float gl_luma(float4 p) { return 0.2126f * p.r + 0.7152f * p.g + 0.0722f * p.b; }\n"
    "kernel void lc_glow_field(texture2d<float, access::read> src [[texture(0)]],\n"
    "                          texture2d<float, access::write> dst [[texture(1)]],\n"
    "                          constant LcrGlowFieldParams &p [[buffer(0)]],\n"
    "                          uint2 gid [[thread_position_in_grid]]) {\n"
    "    if (gid.x >= p.width || gid.y >= p.height) return;\n"
    "    float4 px = src.read(gid);\n"
    "    float v = 0.0f;\n"
    "    if (px.a > 0.0f && isfinite(px.a)) {\n"
    "        float y = gl_luma(px);\n"
    "        if (isfinite(y)) {\n"
    "            float t = clamp((y - 0.60f) / 0.40f, 0.0f, 1.0f);\n"
    "            v = px.a * (t * t * (3.0f - 2.0f * t)) * clamp(y - 0.60f, 0.0f, 1.0f);\n"
    "        }\n"
    "    }\n"
    "    dst.write(float4(v, 0.0f, 0.0f, 0.0f), gid);\n"
    "}\n"
    "kernel void lc_glow_blur(texture2d<float, access::read> src [[texture(0)]],\n"
    "                         texture2d<float, access::write> dst [[texture(1)]],\n"
    "                         constant LcrGlowBlurParams &p [[buffer(0)]],\n"
    "                         device const float *weights [[buffer(1)]],\n"
    "                         uint2 gid [[thread_position_in_grid]]) {\n"
    "    if (gid.x >= p.width || gid.y >= p.height) return;\n"
    "    float sum = 0.0f;\n"
    "    int r = (int)p.radius;\n"
    "    for (int k = 0; k <= 2 * r; ++k) {\n"
    "        if (p.horizontal == 0u) {\n"
    "            int sy = (int)gid.y + k - r;\n"
    "            if (sy >= 0 && (uint)sy < p.height) sum += src.read(uint2(gid.x, (uint)sy)).r * weights[k];\n"
    "        } else {\n"
    "            int sx = (int)gid.x + k - r;\n"
    "            if (sx >= 0 && (uint)sx < p.width) sum += src.read(uint2((uint)sx, gid.y)).r * weights[k];\n"
    "        }\n"
    "    }\n"
    "    dst.write(float4(sum, 0.0f, 0.0f, 0.0f), gid);\n"
    "}\n"
    "kernel void lc_glow_apply(texture2d<float, access::read> src [[texture(0)]],\n"
    "                          texture2d<float, access::read> blurred [[texture(1)]],\n"
    "                          texture2d<float, access::write> dst [[texture(2)]],\n"
    "                          constant LcrGlowApplyParams &p [[buffer(0)]],\n"
    "                          uint2 gid [[thread_position_in_grid]]) {\n"
    "    if (gid.x >= p.width || gid.y >= p.height) return;\n"
    "    float4 px = src.read(gid);\n"
    "    float add = 0.45f * p.strength * blurred.read(gid).r;\n"
    "    if (px.a > 0.0f && add != 0.0f) { px.r += add; px.g += add; px.b += add; }\n"
    "    dst.write(px, gid);\n"
    "}\n";

static id<MTLComputePipelineState> LCGetGlowPipeline(LCPreviewSession *session, NSString *name) {
    static void *assocKey = &assocKey;
    NSMutableDictionary *cache = objc_getAssociatedObject(session, assocKey);
    if (cache == nil) {
        cache = [NSMutableDictionary dictionary];
        objc_setAssociatedObject(session, assocKey, cache, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    }
    id<MTLComputePipelineState> pipe = cache[name];
    if (pipe != nil) return pipe;
    NSError *err = nil;
    NSString *src = [NSString stringWithUTF8String:kGlowKernelSource];
    id<MTLLibrary> lib = [session.device newLibraryWithSource:src options:nil error:&err];
    if (lib == nil) {
        if (err != nil) fprintf(stderr, "lc_glow lib: %s\n", [[err localizedDescription] UTF8String]);
        return nil;
    }
    id<MTLFunction> fn = [lib newFunctionWithName:name];
    if (fn == nil) return nil;
    pipe = [session.device newComputePipelineStateWithFunction:fn error:&err];
    if (pipe == nil) {
        if (err != nil) fprintf(stderr, "lc_glow pipe %s: %s\n", [name UTF8String], [[err localizedDescription] UTF8String]);
        return nil;
    }
    cache[name] = pipe;
    return pipe;
}

static const char *kFinishKernelSource =
    "#include <metal_stdlib>\n"
    "using namespace metal;\n"
    "struct LcrFinishParams {\n"
    "    uint origin_x; uint origin_y; uint full_w; uint full_h;\n"
    "    uint has_film_grain; float film_grain; uint film_grain_step; uint film_seed_hi; uint film_seed_lo;\n"
    "    uint has_fade; float fade;\n"
    "    uint has_vignette; float vig_strength; float vig_inner; float vig_outer;\n"
    "    uint has_spot; float spot_strength; float spot_r; float spot_g; float spot_b;\n"
    "    float spot_cx; float spot_cy; float spot_rx; float spot_ry; float spot_feather; float spot_rot;\n"
    "    uint has_leak; float leak_strength; float leak_r; float leak_g; float leak_b;\n"
    "    float leak_cx; float leak_cy; float leak_rx; float leak_ry; float leak_feather; float leak_rot;\n"
    "    uint has_local_light; float llight_strength; float llight_ev;\n"
    "    float llight_cx; float llight_cy; float llight_rx; float llight_ry; float llight_feather; float llight_rot;\n"
    "    uint has_effect_grain; float effect_grain; uint effect_grain_step; uint effect_seed_hi; uint effect_seed_lo;\n"
    "};\n"
    "inline float lc_fin_luma(float r, float g, float b) { return 0.2126f * r + 0.7152f * g + 0.0722f * b; }\n"
    "inline float lc_fin_smooth(float t) { t = clamp(t, 0.0f, 1.0f); return t * t * (3.0f - 2.0f * t); }\n"
    "inline float lc_fin_hash(ulong seed, uint x, uint y) {\n"
    "    ulong h = seed ^ (((ulong)x) << 32) ^ (ulong)y;\n"
    "    h ^= h >> 33; h *= 0xff51afd7ed558ccdUL;\n"
    "    h ^= h >> 33; h *= 0xc4ceb9fe1a85ec53UL;\n"
    "    h ^= h >> 33;\n"
    "    return (float)(h & 0x00ffffffUL) / 16777216.0f;\n"
    "}\n"
    "inline ulong lc_fin_splitmix(ulong z) {\n"
    "    z = (z ^ (z >> 30)) * 0xbf58476d1ce4e5b9UL;\n"
    "    z = (z ^ (z >> 27)) * 0x94d049bb133111ebUL;\n"
    "    return z ^ (z >> 31);\n"
    "}\n"
    "inline float lc_fin_lattice(ulong seed, ulong i, ulong j) {\n"
    "    ulong key = seed ^ ((i << 32) | (j & 0xffffffffUL));\n"
    "    ulong n = lc_fin_splitmix(key) >> 40;\n"
    "    return (float)n / 8388608.0f - 1.0f;\n"
    "}\n"
    "inline float lc_fin_grain(ulong seed, uint step, uint x, uint y) {\n"
    "    float fx = (float)x / (float)step;\n"
    "    float fy = (float)y / (float)step;\n"
    "    ulong i = (ulong)floor(fx);\n"
    "    ulong j = (ulong)floor(fy);\n"
    "    float tx = fx - (float)i;\n"
    "    float ty = fy - (float)j;\n"
    "    float a = lc_fin_lattice(seed, i, j);\n"
    "    float b = lc_fin_lattice(seed, i + 1UL, j);\n"
    "    float c = lc_fin_lattice(seed, i, j + 1UL);\n"
    "    float d = lc_fin_lattice(seed, i + 1UL, j + 1UL);\n"
    "    return (a * (1.0f - tx) + b * tx) * (1.0f - ty) + (c * (1.0f - tx) + d * tx) * ty;\n"
    "}\n"
    "inline float lc_fin_falloff(float cx_t, float cy_t, float rx_t, float ry_t, float feather_t, float rot_t, float nx, float ny) {\n"
    "    float cx = cx_t / 1000.0f; float cy = cy_t / 1000.0f;\n"
    "    float rx = max(rx_t / 1000.0f, 0.01f); float ry = max(ry_t / 1000.0f, 0.01f);\n"
    "    float angle = rot_t * 3.141592653589793f / 180.0f;\n"
    "    float cos_a = cos(angle); float sin_a = sin(angle);\n"
    "    float dx = nx - cx; float dy = ny - cy;\n"
    "    float x = dx * cos_a + dy * sin_a;\n"
    "    float y = -dx * sin_a + dy * cos_a;\n"
    "    float dist = sqrt((x / rx) * (x / rx) + (y / ry) * (y / ry));\n"
    "    float feather = feather_t / 1000.0f;\n"
    "    float inner = 1.0f - max(feather, 0.01f);\n"
    "    return 1.0f - lc_fin_smooth((dist - inner) / max(feather, 0.01f));\n"
    "}\n"
    "kernel void lc_preview_finish(texture2d<float, access::read> src [[texture(0)]],\n"
    "                              texture2d<float, access::write> dst [[texture(1)]],\n"
    "                              constant LcrFinishParams &p [[buffer(0)]],\n"
    "                              uint2 gid [[thread_position_in_grid]]) {\n"
    "    if (gid.x >= src.get_width() || gid.y >= src.get_height()) return;\n"
    "    float4 px = src.read(gid);\n"
    "    uint ox = p.origin_x + gid.x;\n"
    "    uint oy = p.origin_y + gid.y;\n"
    "    float3 rgb = px.rgb;\n"
    "    if (p.has_film_grain != 0u) {\n"
    "        float t = clamp(lc_fin_luma(rgb.r, rgb.g, rgb.b), 0.0f, 1.0f);\n"
    "        float envelope = 0.035f * p.film_grain * 4.0f * t * (1.0f - t);\n"
    "        ulong seed = ((ulong)p.film_seed_hi << 32) | (ulong)p.film_seed_lo;\n"
    "        float noise = lc_fin_grain(seed, p.film_grain_step, ox, oy);\n"
    "        rgb += float3(envelope * noise);\n"
    "    }\n"
    "    if (px.a > 0.0f) {\n"
    "        float nx = (float)ox / (float)max(p.full_w, 1u);\n"
    "        float ny = (float)oy / (float)max(p.full_h, 1u);\n"
    "        if (p.has_fade != 0u) {\n"
    "            float u = p.fade;\n"
    "            float lifted_r = rgb.r + (1.0f - rgb.r) * 0.12f * u;\n"
    "            float lifted_g = rgb.g + (1.0f - rgb.g) * 0.12f * u;\n"
    "            float lifted_b = rgb.b + (1.0f - rgb.b) * 0.12f * u;\n"
    "            rgb.r += (lifted_r - rgb.r) * u;\n"
    "            rgb.g += (lifted_g - rgb.g) * u;\n"
    "            rgb.b += (lifted_b - rgb.b) * u;\n"
    "        }\n"
    "        if (p.has_vignette != 0u) {\n"
    "            float dx = nx - 0.5f; float dy = ny - 0.5f;\n"
    "            float dist = sqrt(dx * dx + dy * dy) / 0.70710678f;\n"
    "            float t = lc_fin_smooth((dist - p.vig_inner) / max(p.vig_outer - p.vig_inner, 0.01f));\n"
    "            float gain = 1.0f - t * 0.7f * p.vig_strength;\n"
    "            rgb *= gain;\n"
    "        }\n"
    "        if (p.has_spot != 0u) {\n"
    "            float falloff = lc_fin_falloff(p.spot_cx, p.spot_cy, p.spot_rx, p.spot_ry, p.spot_feather, p.spot_rot, nx, ny);\n"
    "            float k = falloff * p.spot_strength;\n"
    "            rgb += float3(p.spot_r, p.spot_g, p.spot_b) * k;\n"
    "        }\n"
    "        if (p.has_leak != 0u) {\n"
    "            float falloff = lc_fin_falloff(p.leak_cx, p.leak_cy, p.leak_rx, p.leak_ry, p.leak_feather, p.leak_rot, nx, ny);\n"
    "            float k = falloff * p.leak_strength;\n"
    "            rgb += float3(p.leak_r, p.leak_g, p.leak_b) * k;\n"
    "        }\n"
    "        if (p.has_local_light != 0u) {\n"
    "            float falloff = lc_fin_falloff(p.llight_cx, p.llight_cy, p.llight_rx, p.llight_ry, p.llight_feather, p.llight_rot, nx, ny);\n"
    "            float gain = exp2(p.llight_ev * falloff * p.llight_strength);\n"
    "            rgb *= gain;\n"
    "        }\n"
    "        if (p.has_effect_grain != 0u) {\n"
    "            uint step = max(p.effect_grain_step, 1u);\n"
    "            uint gx = ox / step;\n"
    "            uint gy = oy / step;\n"
    "            ulong seed = ((ulong)p.effect_seed_hi << 32) | (ulong)p.effect_seed_lo;\n"
    "            float noise = lc_fin_hash(seed, gx, gy);\n"
    "            float amount = (noise - 0.5f) * 0.12f * p.effect_grain;\n"
    "            rgb += float3(amount);\n"
    "        }\n"
    "    }\n"
    "    dst.write(float4(rgb, px.a), gid);\n"
    "}\n";

static id<MTLComputePipelineState> LCGetFinishPipeline(LCPreviewSession *session) {
    static void *assocKey = &assocKey;
    id<MTLComputePipelineState> pipe = objc_getAssociatedObject(session, assocKey);
    if (pipe != nil) return pipe;
    NSError *err = nil;
    NSString *src = [NSString stringWithUTF8String:kFinishKernelSource];
    id<MTLLibrary> lib = [session.device newLibraryWithSource:src options:nil error:&err];
    if (lib == nil) {
        if (err != nil) fprintf(stderr, "lc_finish lib: %s\n", [[err localizedDescription] UTF8String]);
        return nil;
    }
    id<MTLFunction> fn = [lib newFunctionWithName:@"lc_preview_finish"];
    if (fn == nil) return nil;
    pipe = [session.device newComputePipelineStateWithFunction:fn error:&err];
    if (pipe == nil && err != nil) fprintf(stderr, "lc_finish pipe: %s\n", [[err localizedDescription] UTF8String]);
    if (pipe != nil) objc_setAssociatedObject(session, assocKey, pipe, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    return pipe;
}

static id<MTLTexture> LCMakeR32Texture(id<MTLDevice> device, uint32_t w, uint32_t h) {
    MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatR32Float
                                                                                  width:w height:h mipmapped:NO];
    td.usage = MTLTextureUsageShaderRead | MTLTextureUsageShaderWrite;
    td.storageMode = LCTextureStorageMode(device);
    return [device newTextureWithDescriptor:td];
}

static int LCGlowEncode(id<MTLDevice> device, id<MTLCommandBuffer> cb, id<MTLComputePipelineState> pipe,
                        id<MTLTexture> t0, id<MTLTexture> t1, id<MTLTexture> t2,
                        const void *params, size_t paramsLen, const float *weights, uint32_t weightCount,
                        uint32_t w, uint32_t h) {
    id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
    if (enc == nil) return LC_PM_RENDER_FAIL;
    [enc setComputePipelineState:pipe];
    if (t0 != nil) [enc setTexture:t0 atIndex:0];
    if (t1 != nil) [enc setTexture:t1 atIndex:1];
    if (t2 != nil) [enc setTexture:t2 atIndex:2];
    [enc setBytes:params length:paramsLen atIndex:0];
    if (weights != NULL && weightCount > 0) {
        id<MTLBuffer> wb = [device newBufferWithBytes:weights
                                               length:(sizeof(float) * weightCount)
                                              options:MTLResourceStorageModeShared];
        if (wb == nil) return LC_PM_TEXTURE_FAIL;
        [enc setBuffer:wb offset:0 atIndex:1];
    }
    LCDispatch2D(enc, w, h);
    [enc endEncoding];
    return LC_PM_OK;
}

/// 胶片辉光：阈值场 → 可分离有限高斯（先 Y 后 X）→ 等量加到可见接收像素 RGB。
int lc_preview_film_glow(void *session_handle, void *src_tex_handle, float strength, uint32_t radius,
                         const float *weights, uint32_t weight_count, void **out_tex_handle) {
    if (session_handle == NULL || src_tex_handle == NULL || out_tex_handle == NULL || weights == NULL ||
        radius == 0 || weight_count < 2u * radius + 1u) {
        return LC_PM_BAD_ARG;
    }
    @autoreleasepool {
        LCPreviewSession *session = (__bridge LCPreviewSession *)session_handle;
        LCPreviewTextureBox *srcBox = (__bridge LCPreviewTextureBox *)src_tex_handle;
        id<MTLTexture> srcTex = srcBox.texture;
        if (srcTex == nil) return LC_PM_BAD_ARG;
        uint32_t w = (uint32_t)srcTex.width;
        uint32_t h = (uint32_t)srcTex.height;
        id<MTLComputePipelineState> fieldPipe = LCGetGlowPipeline(session, @"lc_glow_field");
        id<MTLComputePipelineState> blurPipe = LCGetGlowPipeline(session, @"lc_glow_blur");
        id<MTLComputePipelineState> applyPipe = LCGetGlowPipeline(session, @"lc_glow_apply");
        if (fieldPipe == nil || blurPipe == nil || applyPipe == nil) return LC_PM_PIPELINE_FAIL;
        id<MTLTexture> fieldTex = LCMakeR32Texture(session.device, w, h);
        id<MTLTexture> tmpTex = LCMakeR32Texture(session.device, w, h);
        id<MTLTexture> dstTex = LCMakeFloatTexture(session.device, w, h);
        if (fieldTex == nil || tmpTex == nil || dstTex == nil) return LC_PM_TEXTURE_FAIL;
        id<MTLCommandBuffer> cb = [session.queue commandBuffer];
        if (cb == nil) return LC_PM_RENDER_FAIL;
        LcrGlowFieldParams field = {w, h};
        LcrGlowBlurParams blurV = {w, h, radius, 0u};
        LcrGlowBlurParams blurH = {w, h, radius, 1u};
        LcrGlowApplyParams apply = {w, h, strength};
        int rc = LCGlowEncode(session.device, cb, fieldPipe, srcTex, fieldTex, nil, &field, sizeof(field), NULL, 0, w, h);
        if (rc != LC_PM_OK) return rc;
        rc = LCGlowEncode(session.device, cb, blurPipe, fieldTex, tmpTex, nil, &blurV, sizeof(blurV), weights, weight_count, w, h);
        if (rc != LC_PM_OK) return rc;
        rc = LCGlowEncode(session.device, cb, blurPipe, tmpTex, fieldTex, nil, &blurH, sizeof(blurH), weights, weight_count, w, h);
        if (rc != LC_PM_OK) return rc;
        rc = LCGlowEncode(session.device, cb, applyPipe, srcTex, fieldTex, dstTex, &apply, sizeof(apply), NULL, 0, w, h);
        if (rc != LC_PM_OK) return rc;
        [cb commit];
        [cb waitUntilCompleted];
        if (cb.status != MTLCommandBufferStatusCompleted) {
            if (cb.error != nil) fprintf(stderr, "lc_glow cb: %s\n", [[cb.error localizedDescription] UTF8String]);
            return LC_PM_RENDER_FAIL;
        }
        LCPreviewTextureBox *box = [[LCPreviewTextureBox alloc] init];
        box.texture = dstTex;
        box.width = w;
        box.height = h;
        box.isFloat = YES;
        *out_tex_handle = (__bridge_retained void *)box;
        return LC_PM_OK;
    }
}

/// O 格收尾：胶片颗粒与构图后点光效（褪色/暗角/光斑/漏光/局部光照/颗粒）。
int lc_preview_finish(void *session_handle, void *src_tex_handle, const LcrFinishParams *params,
                      void **out_tex_handle) {
    if (session_handle == NULL || src_tex_handle == NULL || params == NULL || out_tex_handle == NULL) {
        return LC_PM_BAD_ARG;
    }
    @autoreleasepool {
        LCPreviewSession *session = (__bridge LCPreviewSession *)session_handle;
        LCPreviewTextureBox *srcBox = (__bridge LCPreviewTextureBox *)src_tex_handle;
        id<MTLTexture> srcTex = srcBox.texture;
        if (srcTex == nil) return LC_PM_BAD_ARG;
        uint32_t w = (uint32_t)srcTex.width;
        uint32_t h = (uint32_t)srcTex.height;
        id<MTLComputePipelineState> pipe = LCGetFinishPipeline(session);
        if (pipe == nil) return LC_PM_PIPELINE_FAIL;
        id<MTLTexture> dstTex = LCMakeFloatTexture(session.device, w, h);
        if (dstTex == nil) return LC_PM_TEXTURE_FAIL;
        id<MTLCommandBuffer> cb = [session.queue commandBuffer];
        if (cb == nil) return LC_PM_RENDER_FAIL;
        id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
        if (enc == nil) return LC_PM_RENDER_FAIL;
        [enc setComputePipelineState:pipe];
        [enc setTexture:srcTex atIndex:0];
        [enc setTexture:dstTex atIndex:1];
        [enc setBytes:params length:sizeof(LcrFinishParams) atIndex:0];
        LCDispatch2D(enc, w, h);
        [enc endEncoding];
        [cb commit];
        [cb waitUntilCompleted];
        if (cb.status != MTLCommandBufferStatusCompleted) {
            if (cb.error != nil) fprintf(stderr, "lc_finish cb: %s\n", [[cb.error localizedDescription] UTF8String]);
            return LC_PM_RENDER_FAIL;
        }
        LCPreviewTextureBox *box = [[LCPreviewTextureBox alloc] init];
        box.texture = dstTex;
        box.width = w;
        box.height = h;
        box.isFloat = YES;
        *out_tex_handle = (__bridge_retained void *)box;
        return LC_PM_OK;
    }
}

typedef struct {
    uint32_t origin_x;
    uint32_t origin_y;
    uint32_t full_w;
    uint32_t full_h;
    float vignette;
    float defringe;
} LcrRawPostParams;

static const char *kRawPostKernelSource =
    "#include <metal_stdlib>\n"
    "using namespace metal;\n"
    "struct LcrRawPostParams {\n"
    "    uint origin_x; uint origin_y; uint full_w; uint full_h; float vignette; float defringe;\n"
    "};\n"
    "inline float rp_smooth(float a, float b, float x) {\n"
    "    float t = clamp((x - a) / (b - a), 0.0f, 1.0f);\n"
    "    return t * t * (3.0f - 2.0f * t);\n"
    "}\n"
    "inline float rp_gain(float gx, float gy, uint full_w, uint full_h, float strength) {\n"
    "    if (strength == 0.0f) return 1.0f;\n"
    "    float fw = (float)full_w; float fh = (float)full_h;\n"
    "    if (fw == 0.0f || fh == 0.0f) return 1.0f;\n"
    "    float cx = fw * 0.5f; float cy = fh * 0.5f;\n"
    "    float rx = max(fw * 0.5f, 1.0f); float ry = max(fh * 0.5f, 1.0f);\n"
    "    float dx = (gx - cx) / rx; float dy = (gy - cy) / ry;\n"
    "    float r = sqrt(dx * dx + dy * dy);\n"
    "    float t = rp_smooth(0.45f, 1.0f, r);\n"
    "    return 1.0f + 0.5f * strength * t;\n"
    "}\n"
    "inline float rp_magenta(float3 c) { return min(c.r, c.b) - c.g; }\n"
    "kernel void lc_raw_postprocess(texture2d<float, access::read> src [[texture(0)]],\n"
    "                              texture2d<float, access::write> dst [[texture(1)]],\n"
    "                              constant LcrRawPostParams &p [[buffer(0)]],\n"
    "                              uint2 gid [[thread_position_in_grid]]) {\n"
    "    uint w = src.get_width(); uint h = src.get_height();\n"
    "    if (gid.x >= w || gid.y >= h) return;\n"
    "    float4 px = src.read(gid);\n"
    "    float gx = (float)(p.origin_x + gid.x);\n"
    "    float gy = (float)(p.origin_y + gid.y);\n"
    "    float gain = rp_gain(gx, gy, p.full_w, p.full_h, p.vignette);\n"
    "    float3 rgb = px.rgb * gain;\n"
    "    if (p.defringe > 0.0f) {\n"
    "        float here = rp_magenta(px.rgb * gain);\n"
    "        uint nx = gid.x + 1u < w ? gid.x + 1u : gid.x;\n"
    "        uint ny = gid.y + 1u < h ? gid.y + 1u : gid.y;\n"
    "        float gr = nx == gid.x ? gain : rp_gain((float)(p.origin_x + nx), gy, p.full_w, p.full_h, p.vignette);\n"
    "        float gd = ny == gid.y ? gain : rp_gain(gx, (float)(p.origin_y + ny), p.full_w, p.full_h, p.vignette);\n"
    "        float mr = rp_magenta(src.read(uint2(nx, gid.y)).rgb * gr);\n"
    "        float md = rp_magenta(src.read(uint2(gid.x, ny)).rgb * gd);\n"
    "        float excess = here - min(here, min(mr, md));\n"
    "        if (here > 0.02f && excess > 0.01f) {\n"
    "            float reduce = min(excess * p.defringe, here - 0.02f);\n"
    "            rgb.g += reduce;\n"
    "        }\n"
    "    }\n"
    "    dst.write(float4(rgb, px.a), gid);\n"
    "}\n";

static id<MTLComputePipelineState> LCGetRawPostPipeline(LCPreviewSession *session) {
    static void *assocKey = &assocKey;
    id<MTLComputePipelineState> pipe = objc_getAssociatedObject(session, assocKey);
    if (pipe != nil) return pipe;
    NSError *err = nil;
    NSString *src = [NSString stringWithUTF8String:kRawPostKernelSource];
    id<MTLLibrary> lib = [session.device newLibraryWithSource:src options:nil error:&err];
    if (lib == nil) {
        if (err != nil) fprintf(stderr, "lc_raw_post lib: %s\n", [[err localizedDescription] UTF8String]);
        return nil;
    }
    id<MTLFunction> fn = [lib newFunctionWithName:@"lc_raw_postprocess"];
    if (fn == nil) return nil;
    pipe = [session.device newComputePipelineStateWithFunction:fn error:&err];
    if (pipe == nil && err != nil) fprintf(stderr, "lc_raw_post pipe: %s\n", [[err localizedDescription] UTF8String]);
    if (pipe != nil) objc_setAssociatedObject(session, assocKey, pipe, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    return pipe;
}

/// RAW 显影后处理（整幅语义）：暗角提亮 + 去紫边，坐标按完整 O 格求值。
int lc_preview_raw_postprocess(void *session_handle, void *src_tex_handle, const LcrRawPostParams *params,
                               void **out_tex_handle) {
    if (session_handle == NULL || src_tex_handle == NULL || params == NULL || out_tex_handle == NULL) {
        return LC_PM_BAD_ARG;
    }
    @autoreleasepool {
        LCPreviewSession *session = (__bridge LCPreviewSession *)session_handle;
        LCPreviewTextureBox *srcBox = (__bridge LCPreviewTextureBox *)src_tex_handle;
        id<MTLTexture> srcTex = srcBox.texture;
        if (srcTex == nil) return LC_PM_BAD_ARG;
        uint32_t w = (uint32_t)srcTex.width;
        uint32_t h = (uint32_t)srcTex.height;
        id<MTLComputePipelineState> pipe = LCGetRawPostPipeline(session);
        if (pipe == nil) return LC_PM_PIPELINE_FAIL;
        id<MTLTexture> dstTex = LCMakeFloatTexture(session.device, w, h);
        if (dstTex == nil) return LC_PM_TEXTURE_FAIL;
        id<MTLCommandBuffer> cb = [session.queue commandBuffer];
        if (cb == nil) return LC_PM_RENDER_FAIL;
        id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
        if (enc == nil) return LC_PM_RENDER_FAIL;
        [enc setComputePipelineState:pipe];
        [enc setTexture:srcTex atIndex:0];
        [enc setTexture:dstTex atIndex:1];
        [enc setBytes:params length:sizeof(LcrRawPostParams) atIndex:0];
        LCDispatch2D(enc, w, h);
        [enc endEncoding];
        [cb commit];
        [cb waitUntilCompleted];
        if (cb.status != MTLCommandBufferStatusCompleted) {
            if (cb.error != nil) fprintf(stderr, "lc_raw_post cb: %s\n", [[cb.error localizedDescription] UTF8String]);
            return LC_PM_RENDER_FAIL;
        }
        LCPreviewTextureBox *box = [[LCPreviewTextureBox alloc] init];
        box.texture = dstTex;
        box.width = w;
        box.height = h;
        box.isFloat = YES;
        *out_tex_handle = (__bridge_retained void *)box;
        return LC_PM_OK;
    }
}

typedef struct {
    uint32_t src_x;
    uint32_t src_y;
    uint32_t width;
    uint32_t height;
    uint32_t color_space; // 0 sRGB, 1 Display P3
    uint32_t hdr_mode; // 0 none, 1 SDR shoulder
    float headroom;
    float m[9];
} LcrDisplayTextureParams;

static const char *kDisplayTextureKernelSource =
    "#include <metal_stdlib>\n"
    "using namespace metal;\n"
    "struct LcrDisplayTextureParams {\n"
    "    uint src_x; uint src_y; uint width; uint height; uint color_space; uint hdr_mode; float headroom; float m[9];\n"
    "};\n"
    "static inline float srgb_inverse2(float y) {\n"
    "  y = clamp(y, 0.0f, 1.0f);\n"
    "  return (y <= 0.0031308f) ? (y * 12.92f) : (1.055f * powr(y, 1.0f / 2.4f) - 0.055f);\n"
    "}\n"
    "static inline float u8f(float linear) {\n"
    "  float s = srgb_inverse2(linear);\n"
    "  return floor(clamp(s * 255.0f + 0.5f, 0.0f, 255.0f)) / 255.0f;\n"
    "}\n"
    "static inline float d_luma(float3 rgb) { return 0.2126f * rgb.r + 0.7152f * rgb.g + 0.0722f * rgb.b; }\n"
    "static inline float d_shoulder(float y, float k, float h) {\n"
    "  if (!isfinite(y) || y <= k) return y;\n"
    "  float span = h - k;\n"
    "  if (span <= 0.0f) return y;\n"
    "  float d = y - k;\n"
    "  return k + span * d / (span + d);\n"
    "}\n"
    "static inline float3 d_gamut(float3 rgb, float y, float ceiling) {\n"
    "  if (!isfinite(y) || !isfinite(rgb.x) || !isfinite(rgb.y) || !isfinite(rgb.z)) return float3(0.0f);\n"
    "  ceiling = max(ceiling, 0.0f);\n"
    "  float neutral = clamp(y, 0.0f, ceiling);\n"
    "  float t = 1.0f;\n"
    "  float3 d = rgb - float3(neutral);\n"
    "  if (d.x > 0.0f) t = min(t, (ceiling - neutral) / d.x);\n"
    "  else if (d.x < 0.0f) t = min(t, (0.0f - neutral) / d.x);\n"
    "  if (d.y > 0.0f) t = min(t, (ceiling - neutral) / d.y);\n"
    "  else if (d.y < 0.0f) t = min(t, (0.0f - neutral) / d.y);\n"
    "  if (d.z > 0.0f) t = min(t, (ceiling - neutral) / d.z);\n"
    "  else if (d.z < 0.0f) t = min(t, (0.0f - neutral) / d.z);\n"
    "  t = clamp(t, 0.0f, 1.0f);\n"
    "  return float3(neutral) + t * d;\n"
    "}\n"
    "static inline float3 d_map_hdr(float3 rgb, float3x3 m, uint color_space, float headroom) {\n"
    "  if (!isfinite(rgb.x) || !isfinite(rgb.y) || !isfinite(rgb.z)) return float3(0.0f);\n"
    "  float y = d_luma(rgb);\n"
    "  float mapped = d_shoulder(y, 0.75f, 1.0f);\n"
    "  float ceiling = 1.0f;\n"
    "  float scale = y > 0.0f ? mapped / y : 1.0f;\n"
    "  float3 scaled = rgb * scale;\n"
    "  if (color_space == 1u) {\n"
    "    float3 destination = m * scaled;\n"
    "    float neutral = clamp(mapped, 0.0f, ceiling);\n"
    "    float3 bounded = d_gamut(destination, neutral, ceiling);\n"
    "    float3 diff = destination - float3(neutral);\n"
    "    uint axis = 0u; float best = fabs(diff.x);\n"
    "    if (fabs(diff.y) > best) { axis = 1u; best = fabs(diff.y); }\n"
    "    if (fabs(diff.z) > best) { axis = 2u; }\n"
    "    float delta = diff[axis];\n"
    "    float chroma = fabs(delta) < 1e-6f ? 1.0f : (bounded[axis] - neutral) / delta;\n"
    "    return float3(neutral) + chroma * (scaled - float3(neutral));\n"
    "  }\n"
    "  return d_gamut(scaled, mapped, ceiling);\n"
    "}\n"
    "static inline float3 d_map_edr(float3 rgb, float headroom) {\n"
    "  if (!isfinite(rgb.x) || !isfinite(rgb.y) || !isfinite(rgb.z)) return float3(0.0f);\n"
    "  float h = max(headroom, 1.0f);\n"
    "  float k = 1.0f + 0.75f * (h - 1.0f);\n"
    "  float y = d_luma(rgb);\n"
    "  float mapped = d_shoulder(y, k, h);\n"
    "  float scale = y > 0.0f ? mapped / y : 1.0f;\n"
    "  return d_gamut(rgb * scale, mapped, h);\n"
    "}\n"
    "kernel void lc_preview_display_texture(texture2d<float, access::read> src [[texture(0)]],\n"
    "                                       texture2d<float, access::write> dst [[texture(1)]],\n"
    "                                       constant LcrDisplayTextureParams &p [[buffer(0)]],\n"
    "                                       uint2 gid [[thread_position_in_grid]]) {\n"
    "    if (gid.x >= p.width || gid.y >= p.height) return;\n"
    "    float4 px = src.read(uint2(p.src_x + gid.x, p.src_y + gid.y));\n"
    "    float a = clamp(px.a, 0.0f, 1.0f);\n"
    "    if (a == 0.0f) { dst.write(float4(0.0f), gid); return; }\n"
    "    float3x3 mat = float3x3(float3(p.m[0], p.m[3], p.m[6]), float3(p.m[1], p.m[4], p.m[7]), float3(p.m[2], p.m[5], p.m[8]));\n"
    "    float3 rgb = px.rgb;\n"
    "    if (p.hdr_mode == 1u) {\n"
    "        rgb = d_map_hdr(rgb, mat, p.color_space, p.headroom);\n"
    "        if (p.color_space == 1u) rgb = mat * rgb;\n"
    "    } else if (p.color_space == 1u) {\n"
    "        rgb = mat * rgb;\n"
    "    }\n"
    "    float alpha = floor(clamp(a * 255.0f + 0.5f, 0.0f, 255.0f)) / 255.0f;\n"
    "    dst.write(float4(u8f(rgb.r), u8f(rgb.g), u8f(rgb.b), alpha), gid);\n"
    "}\n"
    "kernel void lc_preview_edr_texture(texture2d<float, access::read> src [[texture(0)]],\n"
    "                                   texture2d<float, access::write> dst [[texture(1)]],\n"
    "                                   constant LcrDisplayTextureParams &p [[buffer(0)]],\n"
    "                                   uint2 gid [[thread_position_in_grid]]) {\n"
    "    if (gid.x >= p.width || gid.y >= p.height) return;\n"
    "    float4 px = src.read(uint2(p.src_x + gid.x, p.src_y + gid.y));\n"
    "    float a = clamp(px.a, 0.0f, 1.0f);\n"
    "    if (a == 0.0f) { dst.write(float4(0.0f), gid); return; }\n"
    "    float3 rgb = d_map_edr(px.rgb, p.headroom);\n"
    "    dst.write(float4(rgb * a, a), gid);\n"
    "}\n";

static id<MTLComputePipelineState> LCGetDisplayTexturePipeline(LCPreviewSession *session) {
    static void *assocKey = &assocKey;
    id<MTLComputePipelineState> pipe = objc_getAssociatedObject(session, assocKey);
    if (pipe != nil) return pipe;
    NSError *err = nil;
    NSString *src = [NSString stringWithUTF8String:kDisplayTextureKernelSource];
    id<MTLLibrary> lib = [session.device newLibraryWithSource:src options:nil error:&err];
    if (lib == nil) {
        if (err != nil) fprintf(stderr, "lc_display_tex lib: %s\n", [[err localizedDescription] UTF8String]);
        return nil;
    }
    id<MTLFunction> fn = [lib newFunctionWithName:@"lc_preview_display_texture"];
    if (fn == nil) return nil;
    pipe = [session.device newComputePipelineStateWithFunction:fn error:&err];
    if (pipe == nil && err != nil) fprintf(stderr, "lc_display_tex pipe: %s\n", [[err localizedDescription] UTF8String]);
    if (pipe != nil) objc_setAssociatedObject(session, assocKey, pipe, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    return pipe;
}

static id<MTLComputePipelineState> LCGetEdrTexturePipeline(LCPreviewSession *session) {
    static void *assocKey = &assocKey;
    id<MTLComputePipelineState> pipe = objc_getAssociatedObject(session, assocKey);
    if (pipe != nil) return pipe;
    NSError *err = nil;
    NSString *src = [NSString stringWithUTF8String:kDisplayTextureKernelSource];
    id<MTLLibrary> lib = [session.device newLibraryWithSource:src options:nil error:&err];
    if (lib == nil) return nil;
    id<MTLFunction> fn = [lib newFunctionWithName:@"lc_preview_edr_texture"];
    if (fn == nil) return nil;
    pipe = [session.device newComputePipelineStateWithFunction:fn error:&err];
    if (pipe == nil && err != nil) fprintf(stderr, "lc_edr_tex pipe: %s\n", [[err localizedDescription] UTF8String]);
    if (pipe != nil) objc_setAssociatedObject(session, assocKey, pipe, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
    return pipe;
}

static void LCFillDisplayParams(LcrDisplayTextureParams *params, uint32_t src_x, uint32_t src_y,
                                uint32_t width, uint32_t height, uint32_t color_space,
                                uint32_t hdr_mode, float headroom, const float *p3_matrix) {
    memset(params, 0, sizeof(*params));
    params->src_x = src_x;
    params->src_y = src_y;
    params->width = width;
    params->height = height;
    params->color_space = color_space;
    params->hdr_mode = hdr_mode;
    params->headroom = headroom;
    params->m[0] = 1.0f; params->m[4] = 1.0f; params->m[8] = 1.0f;
    if (p3_matrix != NULL) {
        for (int i = 0; i < 9; ++i) params->m[i] = p3_matrix[i];
    }
}

/// 把线性 f32 纹理子区转换为 RGBA8Unorm 显示纹理（sRGB / Display P3；hdr_mode=1 时先做 SDR 软肩），不读回 CPU。
int lc_preview_display_texture(void *session_handle, void *src_tex_handle, uint32_t color_space,
                               uint32_t src_x, uint32_t src_y, uint32_t width, uint32_t height,
                               uint32_t hdr_mode, float headroom,
                               const float *p3_matrix, void **out_tex_handle) {
    if (session_handle == NULL || src_tex_handle == NULL || out_tex_handle == NULL || width == 0 || height == 0) {
        return LC_PM_BAD_ARG;
    }
    @autoreleasepool {
        LCPreviewSession *session = (__bridge LCPreviewSession *)session_handle;
        LCPreviewTextureBox *srcBox = (__bridge LCPreviewTextureBox *)src_tex_handle;
        id<MTLTexture> srcTex = srcBox.texture;
        if (srcTex == nil) return LC_PM_BAD_ARG;
        if ((uint64_t)src_x + width > (uint64_t)srcTex.width || (uint64_t)src_y + height > (uint64_t)srcTex.height) {
            return LC_PM_BAD_ARG;
        }
        id<MTLComputePipelineState> pipe = LCGetDisplayTexturePipeline(session);
        if (pipe == nil) return LC_PM_PIPELINE_FAIL;
        MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm
                                                                                      width:width height:height mipmapped:NO];
        td.usage = MTLTextureUsageShaderRead | MTLTextureUsageShaderWrite;
        td.storageMode = LCTextureStorageMode(session.device);
        id<MTLTexture> dstTex = [session.device newTextureWithDescriptor:td];
        if (dstTex == nil) return LC_PM_TEXTURE_FAIL;
        LcrDisplayTextureParams params;
        LCFillDisplayParams(&params, src_x, src_y, width, height, color_space, hdr_mode, headroom, p3_matrix);
        id<MTLCommandBuffer> cb = [session.queue commandBuffer];
        if (cb == nil) return LC_PM_RENDER_FAIL;
        id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
        if (enc == nil) return LC_PM_RENDER_FAIL;
        [enc setComputePipelineState:pipe];
        [enc setTexture:srcTex atIndex:0];
        [enc setTexture:dstTex atIndex:1];
        [enc setBytes:&params length:sizeof(params) atIndex:0];
        LCDispatch2D(enc, width, height);
        [enc endEncoding];
        [cb commit];
        [cb waitUntilCompleted];
        if (cb.status != MTLCommandBufferStatusCompleted) {
            if (cb.error != nil) fprintf(stderr, "lc_display_tex cb: %s\n", [[cb.error localizedDescription] UTF8String]);
            return LC_PM_RENDER_FAIL;
        }
        LCPreviewTextureBox *box = [[LCPreviewTextureBox alloc] init];
        box.texture = dstTex;
        box.width = width;
        box.height = height;
        box.isFloat = NO;
        *out_tex_handle = (__bridge_retained void *)box;
        return LC_PM_OK;
    }
}

/// 把线性 f32 纹理子区按 headroom 映射成扩展线性 RGBA16Float 纹理（alpha 预乘），供原生 EDR 直接呈现。
int lc_preview_display_edr_texture(void *session_handle, void *src_tex_handle,
                                   uint32_t src_x, uint32_t src_y, uint32_t width, uint32_t height,
                                   float headroom, void **out_tex_handle) {
    if (session_handle == NULL || src_tex_handle == NULL || out_tex_handle == NULL || width == 0 || height == 0) {
        return LC_PM_BAD_ARG;
    }
    if (!isfinite(headroom) || headroom <= 1.0f) return LC_PM_BAD_ARG;
    @autoreleasepool {
        LCPreviewSession *session = (__bridge LCPreviewSession *)session_handle;
        LCPreviewTextureBox *srcBox = (__bridge LCPreviewTextureBox *)src_tex_handle;
        id<MTLTexture> srcTex = srcBox.texture;
        if (srcTex == nil) return LC_PM_BAD_ARG;
        if ((uint64_t)src_x + width > (uint64_t)srcTex.width || (uint64_t)src_y + height > (uint64_t)srcTex.height) {
            return LC_PM_BAD_ARG;
        }
        id<MTLComputePipelineState> pipe = LCGetEdrTexturePipeline(session);
        if (pipe == nil) return LC_PM_PIPELINE_FAIL;
        MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA16Float
                                                                                      width:width height:height mipmapped:NO];
        td.usage = MTLTextureUsageShaderRead | MTLTextureUsageShaderWrite;
        td.storageMode = LCTextureStorageMode(session.device);
        id<MTLTexture> dstTex = [session.device newTextureWithDescriptor:td];
        if (dstTex == nil) return LC_PM_TEXTURE_FAIL;
        LcrDisplayTextureParams params;
        LCFillDisplayParams(&params, src_x, src_y, width, height, 0u, 2u, headroom, NULL);
        id<MTLCommandBuffer> cb = [session.queue commandBuffer];
        if (cb == nil) return LC_PM_RENDER_FAIL;
        id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
        if (enc == nil) return LC_PM_RENDER_FAIL;
        [enc setComputePipelineState:pipe];
        [enc setTexture:srcTex atIndex:0];
        [enc setTexture:dstTex atIndex:1];
        [enc setBytes:&params length:sizeof(params) atIndex:0];
        LCDispatch2D(enc, width, height);
        [enc endEncoding];
        [cb commit];
        [cb waitUntilCompleted];
        if (cb.status != MTLCommandBufferStatusCompleted) {
            if (cb.error != nil) fprintf(stderr, "lc_edr_tex cb: %s\n", [[cb.error localizedDescription] UTF8String]);
            return LC_PM_RENDER_FAIL;
        }
        LCPreviewTextureBox *box = [[LCPreviewTextureBox alloc] init];
        box.texture = dstTex;
        box.width = width;
        box.height = height;
        box.isFloat = YES;
        *out_tex_handle = (__bridge_retained void *)box;
        return LC_PM_OK;
    }
}

/// 保留一份 MTLTexture 引用（供原生照片层直接呈现，不经过 CPU 字节）。
void *lc_preview_texture_mtl_retain(void *tex_handle) {
    if (tex_handle == NULL) return NULL;
    LCPreviewTextureBox *box = (__bridge LCPreviewTextureBox *)tex_handle;
    id<MTLTexture> tex = box.texture;
    if (tex == nil) return NULL;
    return (void *)CFBridgingRetain(tex);
}

void lc_preview_texture_mtl_release(void *ref) {
    if (ref == NULL) return;
    (void)CFBridgingRelease(ref);
}

/// 复制纹理盒（同一 MTLTexture 的独立持有者，供帧事件克隆/暂存）。
void *lc_preview_texture_clone(void *tex_handle) {
    if (tex_handle == NULL) return NULL;
    LCPreviewTextureBox *box = (__bridge LCPreviewTextureBox *)tex_handle;
    if (box.texture == nil) return NULL;
    LCPreviewTextureBox *copy = [[LCPreviewTextureBox alloc] init];
    copy.texture = box.texture;
    copy.width = box.width;
    copy.height = box.height;
    copy.isFloat = box.isFloat;
    return (__bridge_retained void *)copy;
}

/// 回读 RGBA8 显示纹理（核对/诊断用，非 f32 纹理）。
int lc_preview_texture_read_rgba8(void *tex_handle, uint8_t *out) {
    if (tex_handle == NULL || out == NULL) return LC_PM_BAD_ARG;
    LCPreviewTextureBox *box = (__bridge LCPreviewTextureBox *)tex_handle;
    if (box.texture == nil || box.isFloat) return LC_PM_BAD_ARG;
    int sync_rc = LCSyncTextureForCPURead(box.texture);
    if (sync_rc != LC_PM_OK) return sync_rc;
    [box.texture getBytes:out bytesPerRow:(NSUInteger)box.width * 4
               fromRegion:MTLRegionMake2D(0, 0, box.width, box.height) mipmapLevel:0];
    return LC_PM_OK;
}

/// 回读 RGBA16Float 显示纹理（核对/诊断用）。
int lc_preview_texture_read_u16(void *tex_handle, uint16_t *out) {
    if (tex_handle == NULL || out == NULL) return LC_PM_BAD_ARG;
    LCPreviewTextureBox *box = (__bridge LCPreviewTextureBox *)tex_handle;
    if (box.texture == nil || !box.isFloat) return LC_PM_BAD_ARG;
    int sync_rc = LCSyncTextureForCPURead(box.texture);
    if (sync_rc != LC_PM_OK) return sync_rc;
    [box.texture getBytes:out bytesPerRow:(NSUInteger)box.width * 8
               fromRegion:MTLRegionMake2D(0, 0, box.width, box.height) mipmapLevel:0];
    return LC_PM_OK;
}

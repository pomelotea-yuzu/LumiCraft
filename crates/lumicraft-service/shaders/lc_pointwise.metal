// V4-05 · 全局逐像素链 Metal 执行段。
//
// 镜像 crates/lumicraft-core/src/exec.rs 的 PointOps（白平衡 → 光调 → 反差 →
// 自然饱和度 → 饱和度）与 exposure.rs 的工作图线性增益；参数由 CPU 侧按同一份
// 配方解释结果传入（不经 GPU 重新解释快照）。只做逐像素计算，alpha 原样保留。
//
// 输入缓冲为只读线性 RGBA f32，输出写到独立缓冲：输入可跨帧缓存复用，不被结果覆盖。
// 只服务交互适窗候选；确认帧、100% 与导出仍由 CPU 正式路径求值。

#include <metal_stdlib>
using namespace metal;

struct PointwiseParams {
    uint width;
    uint height;
    float exposure_gain;
    uint has_white_balance;
    float wb_r;
    float wb_g;
    float wb_b;
    uint has_light;
    float light_brightness;
    float light_highlights;
    float light_shadows;
    float light_whites;
    float light_blacks;
    uint has_contrast;
    float contrast;
    uint has_vibrance;
    float vibrance;
    uint has_saturation;
    float saturation;
};

inline float lc_pw_smoothstep(float a, float b, float x) {
    float t = clamp((x - a) / (b - a), 0.0f, 1.0f);
    return t * t * (3.0f - 2.0f * t);
}

inline float lc_pw_luma(float r, float g, float b) {
    return 0.2126f * r + 0.7152f * g + 0.0722f * b;
}

kernel void lc_pointwise_kernel(
    device const float *src [[buffer(0)]],
    constant PointwiseParams &p [[buffer(1)]],
    device float *dst [[buffer(2)]],
    uint2 gid [[thread_position_in_grid]])
{
    if (gid.x >= p.width || gid.y >= p.height) {
        return;
    }
    uint index = (gid.y * p.width + gid.x) * 4;
    float r = src[index + 0];
    float g = src[index + 1];
    float b = src[index + 2];

    // 曝光线性增益（普通图；RAW 增益恒 1，曝光已在缩放显影里生效一次）。
    r *= p.exposure_gain;
    g *= p.exposure_gain;
    b *= p.exposure_gain;

    // 普通图白平衡：在曝光之后、基础光色之前。
    if (p.has_white_balance != 0u) {
        r *= p.wb_r;
        g *= p.wb_g;
        b *= p.wb_b;
    }

    // 五光调：五项共用入口亮度 Y 一次求指数。
    if (p.has_light != 0u) {
        float y = lc_pw_luma(r, g, b);
        float brightness = lc_pw_smoothstep(0.015f, 0.10f, y) * (1.0f - lc_pw_smoothstep(0.40f, 0.90f, y));
        float highlights = lc_pw_smoothstep(0.45f, 0.80f, y);
        float shadows = 1.0f - lc_pw_smoothstep(0.08f, 0.35f, y);
        float whites = lc_pw_smoothstep(0.78f, 0.97f, y);
        float blacks = 1.0f - lc_pw_smoothstep(0.015f, 0.09f, y);
        float exponent = 0.40f * p.light_brightness * brightness
            + 0.50f * p.light_highlights * highlights
            + 0.55f * p.light_shadows * shadows
            + 0.42f * p.light_whites * whites
            + 0.45f * p.light_blacks * blacks;
        float gain = exp2(exponent);
        r *= gain;
        g *= gain;
        b *= gain;
    }

    // 中灰反差：按本步骤入口亮度与 0.18 的距离求指数。
    if (p.has_contrast != 0u) {
        float y = lc_pw_luma(r, g, b);
        float anchor = clamp(log2(max(y, 1.0e-6f) / 0.18f), -2.0f, 2.0f);
        float gain = exp2(0.30f * p.contrast * anchor / 2.0f);
        r *= gain;
        g *= gain;
        b *= gain;
    }

    // 自然饱和度：保留入口亮度 Y 的色度增益；高饱和区不动。
    if (p.has_vibrance != 0u) {
        float mx = max(max(r, g), b);
        float mn = min(min(r, g), b);
        float saturation_value = (mx - mn) / max(mx, 1.0e-6f);
        float gain = 1.0f + 0.60f * p.vibrance * (1.0f - lc_pw_smoothstep(0.18f, 0.70f, saturation_value));
        float y = lc_pw_luma(r, g, b);
        r = y + (r - y) * gain;
        g = y + (g - y) * gain;
        b = y + (b - y) * gain;
    }

    // 统一饱和度：取自然饱和度之后入口的 Y。
    if (p.has_saturation != 0u) {
        float gain = 1.0f + 0.60f * p.saturation;
        float y = lc_pw_luma(r, g, b);
        r = y + (r - y) * gain;
        g = y + (g - y) * gain;
        b = y + (b - y) * gain;
    }

    dst[index + 0] = r;
    dst[index + 1] = g;
    dst[index + 2] = b;
    // alpha 原样带回（线性值不做任何变换；输入缓冲保持原样供后续帧复用）。
    dst[index + 3] = src[index + 3];
}

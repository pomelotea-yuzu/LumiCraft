// C33 · 镜头虚化散景核（Metal 执行段）。
//
// 逐位映射 crates/lumicraft-core/src/lens_blur.rs::apply_lens_blur 的现行已交付解释
// （R05 冻结：近侧距离用盘偏移 ox.hypot(oy)、引导中性、不过滤 guide）。
// 只算散景核心：输入是已在前缀采样好的完整照片格 P（首发 P=O）线性 RGBA 与相对逆深度场，
// 输出写回同一 src。底板合成、胶片与目标取样仍由共同 CPU 后缀按原顺序处理。
//
// C33 T05/D3：按行带执行（每带由宿主循环 dispatch），输入快照带上下 pad 行；
// 活动工作窗与图宽线性、与带高固定，24MP 不再整图进显存。taps 仍按**全局**坐标
// 判定越界并丢弃（块边不钳位），语义与整图执行逐点一致。
//
// 方向表（unit_disk 的 16 个单位方向）由 CPU 侧算好经 buffer(3) 传入，避免 GPU 的
// cos/sin 与 Rust f32 出现位差；半径/门控全部用 f32 与手写 smoothstep，不用半精度、
// 不用硬件线性采样代替逐 tap 深度/alpha 判定。

#include <metal_stdlib>
using namespace metal;

struct LensParams {
    uint width;       // 全局宽
    uint height;      // 全局高
    uint row0;        // 本带输出首行的全局 y
    uint origin;      // src_in/depth 缓冲首行的全局 y（含 pad）
    float focus;      // 接收点焦深（归一化相对逆深度）
    float strength;   // u = strength_percent / 100
    float rmax;       // max_blur_radius(width, height)
    float rnear;      // blur_radius(1.0, focus, u, rmax)
    uint do_near;     // rnear >= 0.5
    uint rows_out;    // 本带输出行数（整线程组派发时的越界守卫）
};

inline float lc_smoothstep(float a, float b, float x) {
    float span = b - a;
    if (span == 0.0f) {
        return x < a ? 0.0f : 1.0f;
    }
    float t = clamp((x - a) / span, 0.0f, 1.0f);
    return t * t * (3.0f - 2.0f * t);
}

inline float lc_blur_radius(float d, float focus, float u, float rmax) {
    return u * rmax * lc_smoothstep(0.025f, 0.70f, fabs(d - focus));
}

kernel void lc_lens_blur_kernel(
    constant float *src_in [[buffer(0)]],   // 只读输入快照（本带 + pad 行），w*buf_rows*4
    constant float *depth [[buffer(1)]],    // 相对逆深度场（同布局），<0 无效
    constant LensParams &p [[buffer(2)]],
    constant float2 *units [[buffer(3)]],   // 16 个单位方向，(float2)*16
    device float *src_out [[buffer(4)]],    // 本带输出，w*rows_out*4
    uint2 gid [[thread_position_in_grid]])
{
    uint x = gid.x;
    uint local_y = gid.y;
    if (x >= p.width || local_y >= p.rows_out) {
        return;
    }
    uint gy = p.row0 + local_y;
    if (gy >= p.height) {
        return;
    }
    uint pi_out = local_y * p.width + x;
    uint pi = (gy - p.origin) * p.width + x;
    float p_alpha = src_in[pi * 4 + 3];
    if (p_alpha <= 0.0f) {
        // 全透明接收点：RGBA 清零（隐藏 RGB 不参与任何邻域）。
        src_out[pi_out * 4 + 0] = 0.0f;
        src_out[pi_out * 4 + 1] = 0.0f;
        src_out[pi_out * 4 + 2] = 0.0f;
        src_out[pi_out * 4 + 3] = 0.0f;
        return;
    }
    float d_p = depth[pi];
    if (d_p < 0.0f) {
        // 无有效深度：保持原值（从只读快照逐通道写回，不依赖输出初值）。
        src_out[pi_out * 4 + 0] = src_in[pi * 4 + 0];
        src_out[pi_out * 4 + 1] = src_in[pi * 4 + 1];
        src_out[pi_out * 4 + 2] = src_in[pi * 4 + 2];
        src_out[pi_out * 4 + 3] = src_in[pi * 4 + 3];
        return;
    }
    float r_p = lc_blur_radius(d_p, p.focus, p.strength, p.rmax);

    float base_w = 0.0f;
    float3 base_rgb = 0.0f;
    float near_w = 0.0f;
    float3 near_rgb = 0.0f;

    // 17 盘点：k=0 恒为中心，k=1..16 按 r_p 缩放 CPU 预置单位方向。
    for (int k = 0; k < 17; ++k) {
        float ox = 0.0f;
        float oy = 0.0f;
        if (k > 0) {
            float2 dir = units[k - 1];
            ox = r_p * dir.x;
            oy = r_p * dir.y;
        }
        float px = float(x) + ox;
        float py = float(gy) + oy;
        float gxf = floor(px);
        float gyf = floor(py);
        float fx = px - gxf;
        float fy = py - gyf;
        int x0 = int(gxf);
        int y0 = int(gyf);

        // 每盘点最多四个双线性子 tap，顺序与 CPU 的 expand_disk_point 一致。
        for (int s = 0; s < 4; ++s) {
            float b;
            int tx;
            int ty;
            if (s == 0) {
                b = (1.0f - fx) * (1.0f - fy); tx = x0;     ty = y0;
            } else if (s == 1) {
                b = fx * (1.0f - fy);              tx = x0 + 1; ty = y0;
            } else if (s == 2) {
                b = (1.0f - fx) * fy;              tx = x0;     ty = y0 + 1;
            } else {
                b = fx * fy;                       tx = x0 + 1; ty = y0 + 1;
            }
            if (b <= 0.0f) {
                continue;
            }
            // 全局坐标判定图外：块边不钳位，pad 只提供真实邻行。
            if (tx < 0 || ty < 0 || tx >= int(p.width) || ty >= int(p.height)) {
                continue;
            }
            uint qi = (uint(ty) - p.origin) * p.width + uint(tx);
            float a_q = src_in[qi * 4 + 3];
            if (a_q <= 0.0f) {
                continue;
            }
            float d_q = depth[qi];
            if (d_q < 0.0f) {
                continue;
            }

            // 底色：深度接近度门控（保焦内、去远色混入）。
            float gate = 1.0f - lc_smoothstep(0.035f, 0.10f, fabs(d_q - d_p));
            float wb = b * a_q * gate;
            if (wb > 0.0f) {
                base_rgb += wb * float3(src_in[qi * 4 + 0], src_in[qi * 4 + 1], src_in[qi * 4 + 2]);
                base_w += wb;
            }

            // 近侧遮挡：只收比接收点/焦平面更近的样点；距离用盘偏移（R05 现行解释）。
            if (p.do_near != 0u && d_q > fmax(d_p + 0.035f, p.focus + 0.025f)) {
                float rq = lc_blur_radius(d_q, p.focus, p.strength, p.rmax);
                if (rq > 0.0f) {
                    float distance = sqrt(ox * ox + oy * oy);
                    float v = b * a_q * (1.0f - lc_smoothstep(0.0f, 1.0f, distance / rq));
                    if (v > 0.0f) {
                        near_rgb += v * float3(src_in[qi * 4 + 0], src_in[qi * 4 + 1], src_in[qi * 4 + 2]);
                        near_w += v;
                    }
                }
            }
        }
    }

    float3 rgb;
    if (base_w > 0.0f && r_p >= 0.5f) {
        rgb = base_rgb / base_w;
    } else {
        rgb = float3(src_in[pi * 4 + 0], src_in[pi * 4 + 1], src_in[pi * 4 + 2]);
    }
    if (near_w > 0.0f) {
        float cover = clamp(2.0f * near_w / 17.0f, 0.0f, 1.0f);
        float3 near_c = near_rgb / near_w;
        rgb = rgb * (1.0f - cover) + near_c * cover;
    }
    src_out[pi_out * 4 + 0] = rgb.x;
    src_out[pi_out * 4 + 1] = rgb.y;
    src_out[pi_out * 4 + 2] = rgb.z;
    src_out[pi_out * 4 + 3] = p_alpha;
}

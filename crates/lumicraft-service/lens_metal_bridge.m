// C33 · 随包散景 Metal 适配层。
//
// 只接收调用方已采样好的完整照片格 P 线性 RGBA 与相对逆深度场，只向调用方交付同格
// 虚化后的线性 RGBA。shader 源码由调用方以内嵌字符串传入（构建期 include_str! 编进
// 二进制，运行期不从工作树找源码、不联网、不依赖现装工具）；Metal 设备/命令/资源
// 全部留在本适配层，不经 Tauri 搬线性图。
//
// 失败如实返回稳定状态码，不静默退回 CPU；CPU 参照只在 Rust 侧显式诊断使用。

#import <Foundation/Foundation.h>
#import <Metal/Metal.h>

#include <stdint.h>
#include <string.h>

// 与 Rust 侧 LensExecStatus 对齐。
enum {
    LC_LENS_OK = 0,
    LC_LENS_NO_DEVICE = 1,
    LC_LENS_NO_SOURCE = 2,
    LC_LENS_LIBRARY_FAIL = 3,
    LC_LENS_PIPELINE_FAIL = 4,
    LC_LENS_BAD_ARG = 5,
    LC_LENS_DISPATCH_FAIL = 6,
    LC_LENS_CANCELLED = 7,
};

/// 设备能力探测：有可用 Metal 设备返回 0，并通过 name_out 写设备名（可为空）。
int lc_lens_metal_available(char *name_out, uint32_t name_cap) {
    id<MTLDevice> device = MTLCreateSystemDefaultDevice();
    if (device == nil) {
        return LC_LENS_NO_DEVICE;
    }
    if (name_out != NULL && name_cap > 0) {
        const char *name = [[device name] UTF8String];
        strncpy(name_out, name != NULL ? name : "metal", name_cap - 1);
        name_out[name_cap - 1] = '\0';
    }
    return LC_LENS_OK;
}

/// 设备支持的 threadgroup 最大宽度（供 Rust 侧选择与记录，不作为像素内容）。
int lc_lens_metal_max_threads(uint32_t *out) {
    id<MTLDevice> device = MTLCreateSystemDefaultDevice();
    if (device == nil) {
        return LC_LENS_NO_DEVICE;
    }
    if (out != NULL) {
        *out = (uint32_t)[device maxThreadsPerThreadgroup].width;
    }
    return LC_LENS_OK;
}

/// 参数块布局必须与 shader 的 LensParams 一致（10 个 4 字节字段）。
typedef struct {
    uint32_t width;
    uint32_t height;
    uint32_t row0;
    uint32_t origin;
    float focus;
    float strength;
    float rmax;
    float rnear;
    uint32_t do_near;
    uint32_t rows_out;
} lc_lens_params;

typedef uint32_t (*lc_lens_stop)(const void *);

/// 公共执行体：库已建好后，按 64 行带在设备上跑散景核。
///
/// T05/D3：每带只物化「本带 + 上下 pad 行」的输入快照、带内深度与带内输出，
/// 活动工作窗与图宽线性、与带高固定；原输入只保留前带 halo，始终按整图全局坐标取样。
static int lc_lens_run(
    id<MTLDevice> device,
    id<MTLLibrary> library,
    float *dst,
    const float *depth,
    const uint32_t width,
    const uint32_t height,
    const uint32_t band,
    const float focus,
    const float strength,
    const float rmax,
    const float rnear,
    const uint32_t do_near,
    const float *units,
    lc_lens_stop stop,
    const void *stop_ctx,
    uint32_t *status_out
) {
    if (stop != NULL && stop(stop_ctx)) {
        if (status_out != NULL) { *status_out = LC_LENS_CANCELLED; }
        return LC_LENS_CANCELLED;
    }
    id<MTLFunction> function = [library newFunctionWithName:@"lc_lens_blur_kernel"];
    if (function == nil) {
        if (status_out != NULL) { *status_out = LC_LENS_PIPELINE_FAIL; }
        return LC_LENS_PIPELINE_FAIL;
    }
    NSError *pipe_error = nil;
    id<MTLComputePipelineState> pipeline =
        [device newComputePipelineStateWithFunction:function error:&pipe_error];
    if (pipeline == nil) {
        if (status_out != NULL) { *status_out = LC_LENS_PIPELINE_FAIL; }
        return LC_LENS_PIPELINE_FAIL;
    }

    // pad 覆盖双线性 taps 的最大整数偏移：floor(±rmax)+1，再留 1 行余量。
    const uint32_t pad = (uint32_t)ceilf(rmax) + 2;
    const NSUInteger row_bytes = (NSUInteger)width * 4 * sizeof(float);
    const NSUInteger depth_row_bytes = (NSUInteger)width * sizeof(float);
    const uint32_t output_rows = MIN(band, height);
    const uint32_t max_window = MIN(output_rows + 2 * pad, height);

    // One bounded window, reused only after the GPU command settles. The only
    // overwritten source values a later band can read are the preceding `pad`
    // original rows; keep exactly those rather than duplicating the whole O grid.
    id<MTLBuffer> src_in = [device newBufferWithLength:(NSUInteger)max_window * row_bytes
                                              options:MTLResourceStorageModeShared];
    id<MTLBuffer> depth_buf = [device newBufferWithLength:(NSUInteger)max_window * depth_row_bytes
                                                 options:MTLResourceStorageModeShared];
    id<MTLBuffer> src_out = [device newBufferWithLength:(NSUInteger)output_rows * row_bytes
                                               options:MTLResourceStorageModeShared];
    id<MTLBuffer> params_buf = [device newBufferWithLength:sizeof(lc_lens_params)
                                                  options:MTLResourceStorageModeShared];
    id<MTLBuffer> units_buf = [device newBufferWithBytes:units
                                                 length:16 * 2 * sizeof(float)
                                                options:MTLResourceStorageModeShared];
    __attribute__((objc_precise_lifetime)) NSMutableData *past = [NSMutableData dataWithLength:(NSUInteger)MIN(pad, height) * row_bytes];
    id<MTLCommandQueue> queue = [device newCommandQueue];
    if (src_in == nil || depth_buf == nil || src_out == nil || params_buf == nil ||
        units_buf == nil || past == nil || queue == nil) {
        if (status_out != NULL) { *status_out = LC_LENS_DISPATCH_FAIL; }
        return LC_LENS_DISPATCH_FAIL;
    }
    uint8_t *window = [src_in contents];
    uint8_t *saved = [past mutableBytes];
    uint8_t *source = (uint8_t *)dst;
    for (uint32_t row0 = 0; row0 < height;) {
      @autoreleasepool {
        if (stop != NULL && stop(stop_ctx)) {
            if (status_out != NULL) { *status_out = LC_LENS_CANCELLED; }
            return LC_LENS_CANCELLED;
        }
        const uint32_t rows_out = MIN(band, height - row0);
        const uint32_t origin = (row0 > pad) ? (row0 - pad) : 0;
        const uint32_t next = row0 + rows_out;
        const uint32_t end = next + MIN(pad, height - next);
        const uint32_t buf_rows = end - origin;
        const NSUInteger intro = (NSUInteger)(row0 - origin) * row_bytes;
        if (intro > 0) { memcpy(window, saved, intro); }
        memcpy(window + intro, source + (NSUInteger)row0 * row_bytes,
               (NSUInteger)(end - row0) * row_bytes);
        memcpy([depth_buf contents], depth + (NSUInteger)origin * width,
               (NSUInteger)buf_rows * depth_row_bytes);

        lc_lens_params params;
        params.width = width;
        params.height = height;
        params.row0 = row0;
        params.origin = origin;
        params.focus = focus;
        params.strength = strength;
        params.rmax = rmax;
        params.rnear = rnear;
        params.do_near = do_near;
        params.rows_out = rows_out;
        memcpy([params_buf contents], &params, sizeof(params));
        id<MTLCommandBuffer> cmd = [queue commandBuffer];
        id<MTLComputeCommandEncoder> encoder = [cmd computeCommandEncoder];
        if (cmd == nil || encoder == nil) {
            if (status_out != NULL) { *status_out = LC_LENS_DISPATCH_FAIL; }
            return LC_LENS_DISPATCH_FAIL;
        }
        [encoder setComputePipelineState:pipeline];
        [encoder setBuffer:src_in offset:0 atIndex:0];
        [encoder setBuffer:depth_buf offset:0 atIndex:1];
        [encoder setBuffer:params_buf offset:0 atIndex:2];
        [encoder setBuffer:units_buf offset:0 atIndex:3];
        [encoder setBuffer:src_out offset:0 atIndex:4];

        MTLSize tg = MTLSizeMake(8, 8, 1);
        NSUInteger max_tg = [pipeline maxTotalThreadsPerThreadgroup];
        if (max_tg < 64) { tg = MTLSizeMake(4, 4, 1); }
        // 按整线程组向上取整派发（不依赖非均匀线程组）；内核按全局坐标与本带行数越界返回。
        MTLSize groups = MTLSizeMake(((NSUInteger)width + tg.width - 1) / tg.width,
                                     ((NSUInteger)rows_out + tg.height - 1) / tg.height, 1);
        [encoder dispatchThreadgroups:groups threadsPerThreadgroup:tg];
        [encoder endEncoding];
        if (stop != NULL && stop(stop_ctx)) {
            if (status_out != NULL) { *status_out = LC_LENS_CANCELLED; }
            return LC_LENS_CANCELLED;
        }
        [cmd commit];
        [cmd waitUntilCompleted];

        if ([cmd status] != MTLCommandBufferStatusCompleted) {
            if (status_out != NULL) { *status_out = LC_LENS_DISPATCH_FAIL; }
            return LC_LENS_DISPATCH_FAIL;
        }
        // The driver has settled. Never expose or reuse partial work as a result.
        if (stop != NULL && stop(stop_ctx)) {
            if (status_out != NULL) { *status_out = LC_LENS_CANCELLED; }
            return LC_LENS_CANCELLED;
        }
        if (next < height) {
            const uint32_t next_origin = (next > pad) ? next - pad : 0;
            memcpy(saved, window + (NSUInteger)(next_origin - origin) * row_bytes,
                   (NSUInteger)(next - next_origin) * row_bytes);
        }
        memcpy(source + (NSUInteger)row0 * row_bytes, [src_out contents],
               (NSUInteger)rows_out * row_bytes);
        row0 = next;
      }
    }

    if (status_out != NULL) { *status_out = LC_LENS_OK; }
    return LC_LENS_OK;
}

/// 执行一次散景核心（构建期无 metal 工具链时的源码形态）。
///
/// src: in/out，w*h*4 个 float（线性 RGBA）；depth: w*h 个 float；units: 16 个 float2。
/// source: shader 源码 C 字符串；status_out: 失败诊断码。
/// 返回 0 成功，非 0 见枚举；任何失败都不改写出参语义、不降级 CPU。
int lc_lens_metal_apply(
    float *dst,
    const float *depth,
    const uint32_t width,
    const uint32_t height,
    const uint32_t band,
    const float focus,
    const float strength,
    const float rmax,
    const float rnear,
    const uint32_t do_near,
    const float *units,       // 16 * 2 floats
    const char *source,
    lc_lens_stop stop,
    const void *stop_ctx,
    uint32_t *status_out
) {
    if (dst == NULL || depth == NULL || units == NULL || source == NULL ||
        width == 0 || height == 0 || band == 0 || band > 128) {
        if (status_out != NULL) { *status_out = LC_LENS_BAD_ARG; }
        return LC_LENS_BAD_ARG;
    }

    @autoreleasepool {
        id<MTLDevice> device = MTLCreateSystemDefaultDevice();
        if (device == nil) {
            if (status_out != NULL) { *status_out = LC_LENS_NO_DEVICE; }
            return LC_LENS_NO_DEVICE;
        }

        NSString *source_text = [NSString stringWithUTF8String:source];
        if (source_text == nil) {
            if (status_out != NULL) { *status_out = LC_LENS_NO_SOURCE; }
            return LC_LENS_NO_SOURCE;
        }
        NSError *lib_error = nil;
        id<MTLLibrary> library = [device newLibraryWithSource:source_text
                                                      options:nil
                                                        error:&lib_error];
        if (library == nil) {
            if (status_out != NULL) { *status_out = LC_LENS_LIBRARY_FAIL; }
            return LC_LENS_LIBRARY_FAIL;
        }
        return lc_lens_run(device, library, dst, depth, width, height, band, focus, strength,
                           rmax, rnear, do_near, units, stop, stop_ctx, status_out);
    }
}

/// 执行一次散景核心（构建期预编译 `.metallib` 形态，D1 发布口径）。
///
/// 与源码形态共用同一执行体与失败语义；`library_bytes` 是随包带入的预编译库。
int lc_lens_metal_apply_mlib(
    float *dst,
    const float *depth,
    const uint32_t width,
    const uint32_t height,
    const uint32_t band,
    const float focus,
    const float strength,
    const float rmax,
    const float rnear,
    const uint32_t do_near,
    const float *units,
    const uint8_t *library_bytes,
    size_t library_len,
    lc_lens_stop stop,
    const void *stop_ctx,
    uint32_t *status_out
) {
    if (dst == NULL || depth == NULL || units == NULL ||
        library_bytes == NULL || library_len == 0 || width == 0 || height == 0 || band == 0 || band > 128) {
        if (status_out != NULL) { *status_out = LC_LENS_BAD_ARG; }
        return LC_LENS_BAD_ARG;
    }

    @autoreleasepool {
        id<MTLDevice> device = MTLCreateSystemDefaultDevice();
        if (device == nil) {
            if (status_out != NULL) { *status_out = LC_LENS_NO_DEVICE; }
            return LC_LENS_NO_DEVICE;
        }
        dispatch_data_t data = dispatch_data_create(library_bytes, library_len, NULL,
                                                    DISPATCH_DATA_DESTRUCTOR_DEFAULT);
        NSError *lib_error = nil;
        id<MTLLibrary> library = [device newLibraryWithData:data error:&lib_error];
        if (library == nil) {
            if (status_out != NULL) { *status_out = LC_LENS_LIBRARY_FAIL; }
            return LC_LENS_LIBRARY_FAIL;
        }
        return lc_lens_run(device, library, dst, depth, width, height, band, focus, strength,
                           rmax, rnear, do_near, units, stop, stop_ctx, status_out);
    }
}

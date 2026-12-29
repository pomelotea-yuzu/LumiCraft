// V4-05 · 全局逐像素链 Metal 适配层。
//
// 只接收已按配方解释好的线性 RGBA f32 图与参数块，在 GPU 上跑逐像素链并回传。
// 输入与输出使用两块独立共享缓冲：输入可在 CPU↔GPU 帧间缓存不被结果覆盖。
// 设备/命令队列/管线/缓冲都留在本适配层，Rust 侧只传字节与持久句柄。
// 失败如实返回状态码，由调用方回退 CPU 交互候选；不静默产出一半结果。

#import <Foundation/Foundation.h>
#import <Metal/Metal.h>

#include <stdint.h>
#include <string.h>

enum {
    LC_PW_OK = 0,
    LC_PW_NO_DEVICE = 1,
    LC_PW_NO_SOURCE = 2,
    LC_PW_LIBRARY_FAIL = 3,
    LC_PW_PIPELINE_FAIL = 4,
    LC_PW_BAD_ARG = 5,
    LC_PW_DISPATCH_FAIL = 6,
};

/// 持久执行上下文：设备、队列、计算管线与随尺寸复用的线性 RGBA f32 输入/输出缓冲。
@interface LCPointwiseContext : NSObject
@property (nonatomic, strong) id<MTLDevice> device;
@property (nonatomic, strong) id<MTLCommandQueue> queue;
@property (nonatomic, strong) id<MTLComputePipelineState> pipeline;
@property (nonatomic, strong) id<MTLBuffer> input;
@property (nonatomic, strong) id<MTLBuffer> output;
@property (nonatomic, assign) uint32_t width;
@property (nonatomic, assign) uint32_t height;
@end

@implementation LCPointwiseContext
@end

/// 设备能力探测：有可用 Metal 设备返回 0，并通过 name_out 写设备名。
int lc_pointwise_metal_available(char *name_out, uint32_t name_cap) {
    id<MTLDevice> device = MTLCreateSystemDefaultDevice();
    if (device == nil) {
        return LC_PW_NO_DEVICE;
    }
    if (name_out != NULL && name_cap > 0) {
        const char *name = [[device name] UTF8String];
        strncpy(name_out, name != NULL ? name : "metal", name_cap - 1);
        name_out[name_cap - 1] = '\0';
    }
    return LC_PW_OK;
}

/// 建一个指定尺寸的执行上下文。二选一传入 mlib（预编译库字节）或 source（内嵌源码）。
/// 返回不透明句柄（调用方负责 destroy），失败返回 NULL 并写 status_out。
void *lc_pointwise_metal_create(
    uint32_t width,
    uint32_t height,
    const uint8_t *mlib,
    size_t mlib_len,
    const char *source,
    uint32_t *status_out)
{
    if (width == 0 || height == 0 || (mlib == NULL && source == NULL)) {
        if (status_out != NULL) { *status_out = LC_PW_BAD_ARG; }
        return NULL;
    }
    @autoreleasepool {
        id<MTLDevice> device = MTLCreateSystemDefaultDevice();
        if (device == nil) {
            if (status_out != NULL) { *status_out = LC_PW_NO_DEVICE; }
            return NULL;
        }
        NSError *error = nil;
        id<MTLLibrary> library = nil;
        if (mlib != NULL) {
            if (mlib_len == 0) {
                if (status_out != NULL) { *status_out = LC_PW_NO_SOURCE; }
                return NULL;
            }
            NSData *data = [NSData dataWithBytes:mlib length:mlib_len];
            library = [device newLibraryWithData:data error:&error];
        } else {
            NSString *text = [NSString stringWithUTF8String:source];
            if (text == nil) {
                if (status_out != NULL) { *status_out = LC_PW_NO_SOURCE; }
                return NULL;
            }
            library = [device newLibraryWithSource:text options:nil error:&error];
        }
        if (library == nil) {
            if (status_out != NULL) { *status_out = LC_PW_LIBRARY_FAIL; }
            return NULL;
        }
        id<MTLFunction> function = [library newFunctionWithName:@"lc_pointwise_kernel"];
        if (function == nil) {
            if (status_out != NULL) { *status_out = LC_PW_PIPELINE_FAIL; }
            return NULL;
        }
        id<MTLComputePipelineState> pipeline =
            [device newComputePipelineStateWithFunction:function error:&error];
        if (pipeline == nil) {
            if (status_out != NULL) { *status_out = LC_PW_PIPELINE_FAIL; }
            return NULL;
        }
        const NSUInteger length = (NSUInteger)width * (NSUInteger)height * 4 * sizeof(float);
        id<MTLBuffer> input = [device newBufferWithLength:length
                                                 options:MTLResourceStorageModeShared];
        id<MTLBuffer> output = [device newBufferWithLength:length
                                                  options:MTLResourceStorageModeShared];
        id<MTLCommandQueue> queue = [device newCommandQueue];
        if (input == nil || output == nil || queue == nil) {
            if (status_out != NULL) { *status_out = LC_PW_DISPATCH_FAIL; }
            return NULL;
        }
        LCPointwiseContext *ctx = [[LCPointwiseContext alloc] init];
        ctx.device = device;
        ctx.queue = queue;
        ctx.pipeline = pipeline;
        ctx.input = input;
        ctx.output = output;
        ctx.width = width;
        ctx.height = height;
        if (status_out != NULL) { *status_out = LC_PW_OK; }
        return (__bridge_retained void *)ctx;
    }
}

void lc_pointwise_metal_destroy(void *handle) {
    if (handle == NULL) {
        return;
    }
    @autoreleasepool {
        LCPointwiseContext *ctx = (__bridge_transfer LCPointwiseContext *)handle;
        (void)ctx;
    }
}

/// 把线性 RGBA f32 图按行跨距拷进设备共享缓冲（RGB 与 alpha 全量拷贝）。
int lc_pointwise_metal_upload(
    void *handle,
    const float *src,
    uint32_t stride_samples)
{
    if (handle == NULL || src == NULL) {
        return LC_PW_BAD_ARG;
    }
    LCPointwiseContext *ctx = (__bridge LCPointwiseContext *)handle;
    const uint32_t width = ctx.width;
    const uint32_t height = ctx.height;
    const size_t row_floats = (size_t)width * 4;
    if (stride_samples < row_floats) {
        return LC_PW_BAD_ARG;
    }
    float *dst = (float *)[ctx.input contents];
    if (dst == NULL) {
        return LC_PW_DISPATCH_FAIL;
    }
    if ((size_t)stride_samples == row_floats) {
        memcpy(dst, src, row_floats * height * sizeof(float));
    } else {
        for (uint32_t y = 0; y < height; ++y) {
            memcpy(dst + (size_t)y * row_floats,
                   src + (size_t)y * stride_samples,
                   row_floats * sizeof(float));
        }
    }
    return LC_PW_OK;
}

/// 以参数块在设备上原地跑逐像素链，然后把结果按紧凑 RGBA f32 行拷回 dst。
int lc_pointwise_metal_run(
    void *handle,
    const void *params,
    uint32_t params_len,
    float *dst)
{
    if (handle == NULL || params == NULL || dst == NULL || params_len == 0) {
        return LC_PW_BAD_ARG;
    }
    @autoreleasepool {
        LCPointwiseContext *ctx = (__bridge LCPointwiseContext *)handle;
        id<MTLCommandBuffer> cmd = [ctx.queue commandBuffer];
        id<MTLComputeCommandEncoder> encoder = [cmd computeCommandEncoder];
        if (cmd == nil || encoder == nil) {
            return LC_PW_DISPATCH_FAIL;
        }
        [encoder setComputePipelineState:ctx.pipeline];
        [encoder setBuffer:ctx.input offset:0 atIndex:0];
        [encoder setBytes:params length:params_len atIndex:1];
        [encoder setBuffer:ctx.output offset:0 atIndex:2];
        MTLSize tg = MTLSizeMake(16, 16, 1);
        if ([ctx.pipeline maxTotalThreadsPerThreadgroup] < 256) {
            tg = MTLSizeMake(8, 8, 1);
        }
        // 按整线程组向上取整派发（不依赖非均匀线程组）；内核自带 gid 越界返回。
        MTLSize groups = MTLSizeMake(((NSUInteger)ctx.width + tg.width - 1) / tg.width,
                                     ((NSUInteger)ctx.height + tg.height - 1) / tg.height, 1);
        [encoder dispatchThreadgroups:groups threadsPerThreadgroup:tg];
        [encoder endEncoding];
        [cmd commit];
        [cmd waitUntilCompleted];
        if ([cmd status] != MTLCommandBufferStatusCompleted) {
            return LC_PW_DISPATCH_FAIL;
        }
        const float *result = (const float *)[ctx.output contents];
        if (result == NULL) {
            return LC_PW_DISPATCH_FAIL;
        }
        const size_t total = (size_t)ctx.width * (size_t)ctx.height * 4;
        memcpy(dst, result, total * sizeof(float));
        return LC_PW_OK;
    }
}

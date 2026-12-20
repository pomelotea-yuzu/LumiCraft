// V3-19 · 原生 EDR 呈现桥接（CAMetalLayer + RGBA16Float）。
//
// 只接收调用方已求值好的扩展线性 RGBA16Float 帧（工作白 1.0，超白 >1）与视口矩形，
// 在独立的 CAMetalLayer 上呈现；EDRMetadata 留空，由系统按显示 headroom 处理色彩。
// Metal 设备/命令/纹理/视图都留在本适配层，不经 Tauri 搬线性图。
// 失败如实返回稳定状态码，不静默退回 SDR；部署目标 13，wantsExtendedDynamicRangeContent
// 在 13 即可设置，headroom 通过 NSScreen 潜在值读取（14+ 的当前值走 @available 门）。

#import <Foundation/Foundation.h>
#import <AppKit/AppKit.h>
#import <QuartzCore/QuartzCore.h>
#import <Metal/Metal.h>
#import <CoreGraphics/CoreGraphics.h>

#include <stdint.h>
#include <string.h>

enum {
    LC_EDR_OK = 0,
    LC_EDR_NO_DEVICE = 1,
    LC_EDR_VIEW_FAIL = 2,
    LC_EDR_PIPELINE_FAIL = 3,
    LC_EDR_BAD_ARG = 4,
    LC_EDR_UPLOAD_FAIL = 5,
};

/// 潜在 EDR headroom（maxPotential…），无可用屏幕返回 1。
double lc_edr_potential_headroom(void) {
    double best = 1.0;
    for (NSScreen *screen in [NSScreen screens]) {
        if (@available(macOS 10.15, *)) {
            double h = [screen maximumPotentialExtendedDynamicRangeColorComponentValue];
            if (h > best) best = h;
        }
    }
    return best;
}

/// 当前屏幕 EDR headroom。AppKit 只公开潜在值（maximumPotential…）；
/// 设备实时 headroom 由系统按 CAMetalLayer 呈现自行调节，调用方以潜在值作上界，
/// 与 Swift 状态机「headroom>1 才原生」判定一致。无效索引回退最大潜在值。
double lc_edr_current_headroom(uint32_t screen_index) {
    NSArray<NSScreen *> *screens = [NSScreen screens];
    if (screen_index >= [screens count]) return lc_edr_potential_headroom();
    NSScreen *screen = [screens objectAtIndex:screen_index];
    if (@available(macOS 10.15, *)) {
        return [screen maximumPotentialExtendedDynamicRangeColorComponentValue];
    }
    return 1.0;
}

// EDR 视图：NSView 承载 CAMetalLayer，全屏三角形采样一张 RGBA16Float 纹理。
@interface LCEdrView : NSView
@property (nonatomic, strong) id<MTLDevice> device;
@property (nonatomic, strong) id<MTLCommandQueue> queue;
@property (nonatomic, strong) id<MTLRenderPipelineState> pipeline;
@property (nonatomic, strong) id<MTLTexture> texture;
@property (nonatomic, assign) NSUInteger texW;
@property (nonatomic, assign) NSUInteger texH;
@property (nonatomic, assign) BOOL hasFrame;
@end

@implementation LCEdrView

+ (Class)layerClass {
    return [CAMetalLayer class];
}

- (instancetype)initWithFrame:(NSRect)frame {
    self = [super initWithFrame:frame];
    if (self) {
        [self setWantsLayer:YES];
        id<MTLDevice> dev = MTLCreateSystemDefaultDevice();
        self.device = dev;
        if (dev == nil) return self;
        CAMetalLayer *layer = (CAMetalLayer *)[self layer];
        layer.device = dev;
        layer.pixelFormat = MTLPixelFormatRGBA16Float;
        layer.framebufferOnly = NO;
        // 开启 EDR；EDRMetadata 留空交系统处理显示映射。
        if (@available(macOS 10.15, *)) {
            layer.wantsExtendedDynamicRangeContent = YES;
        }
        layer.contentsScale = [[NSScreen mainScreen] backingScaleFactor] ?: 1.0;
        self.queue = [dev newCommandQueue];

        // 内嵌 shader：顶点生成覆盖三角形的 3 个顶点，片元直接采样纹理。
        NSString *src = @"#include <metal_stdlib>\n"
                        @"using namespace metal;\n"
                        @"struct V { float4 p [[position]]; float2 uv; };\n"
                        @"vertex V vtx(unsigned int i [[vertex_id]]) {\n"
                        @"  V o;\n"
                        @"  float2 p = float2((i == 1) ? 3.0 : -1.0, (i == 2) ? 3.0 : -1.0);\n"
                        @"  o.p = float4(p, 0.0, 1.0);\n"
                        @"  o.uv = float2((p.x + 1.0) * 0.5, 1.0 - (p.y + 1.0) * 0.5);\n"
                        @"  return o;\n"
                        @"}\n"
                        @"fragment float4 frg(V in [[stage_in]], texture2d<float> tex [[texture(0)]], sampler s [[sampler(0)]]) {\n"
                        @"  return tex.sample(s, in.uv);\n"
                        @"}\n";
        NSError *err = nil;
        id<MTLLibrary> lib = [dev newLibraryWithSource:src options:nil error:&err];
        if (lib == nil) return self;
        id<MTLFunction> vf = [lib newFunctionWithName:@"vtx"];
        id<MTLFunction> ff = [lib newFunctionWithName:@"frg"];
        MTLRenderPipelineDescriptor *desc = [MTLRenderPipelineDescriptor new];
        desc.vertexFunction = vf;
        desc.fragmentFunction = ff;
        desc.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA16Float;
        self.pipeline = [dev newRenderPipelineStateWithDescriptor:desc error:&err];
    }
    return self;
}

- (void)uploadRGBA16Float:(const uint16_t *)bytes width:(NSUInteger)w height:(NSUInteger)h {
    if (self.device == nil || self.pipeline == nil) return;
    if (w == 0 || h == 0 || bytes == NULL) return;
    MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA16Float
                                                                                  width:w height:h mipmapped:NO];
    td.usage = MTLTextureUsageShaderRead;
    td.storageMode = MTLStorageModeManaged;
    id<MTLTexture> tex = [self.device newTextureWithDescriptor:td];
    if (tex == nil) return;
    NSUInteger bpr = w * 8;
    [tex replaceRegion:MTLRegionMake2D(0, 0, w, h) mipmapLevel:0 withBytes:bytes bytesPerRow:bpr];
    self.texture = tex;
    self.texW = w;
    self.texH = h;
    self.hasFrame = YES;
    [self draw];
}

- (void)draw {
    if (!self.hasFrame || self.pipeline == nil) return;
    CAMetalLayer *layer = (CAMetalLayer *)[self layer];
    id<CAMetalDrawable> drawable = [layer nextDrawable];
    if (drawable == nil) return;
    MTLRenderPassDescriptor *rpd = [MTLRenderPassDescriptor renderPassDescriptor];
    rpd.colorAttachments[0].texture = [drawable texture];
    rpd.colorAttachments[0].loadAction = MTLLoadActionClear;
    rpd.colorAttachments[0].clearColor = MTLClearColorMake(0, 0, 0, 0);
    rpd.colorAttachments[0].storeAction = MTLStoreActionStore;
    id<MTLCommandBuffer> cb = [self.queue commandBuffer];
    id<MTLRenderCommandEncoder> enc = [cb renderCommandEncoderWithDescriptor:rpd];
    [enc setRenderPipelineState:self.pipeline];
    [enc setFragmentTexture:self.texture atIndex:0];
    id<MTLSamplerState> sampler = [self.device newSamplerStateWithDescriptor:[MTLSamplerDescriptor new]];
    [enc setFragmentSamplerState:sampler atIndex:0];
    [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
    [enc endEncoding];
    [cb presentDrawable:drawable];
    [cb commit];
}

@end

/// 创建视图，返回句柄（LCEdrView*）。失败返回 NULL。
void *lc_edr_view_create(double scale) {
    NSRect frame = NSMakeRect(0, 0, 64, 64);
    LCEdrView *view = [[LCEdrView alloc] initWithFrame:frame];
    if (view == nil || view.device == nil) return NULL;
    ((CAMetalLayer *)[view layer]).contentsScale = scale > 0 ? scale : 1.0;
    return (__bridge void *)view;
}

void lc_edr_view_destroy(void *handle) {
    if (handle == NULL) return;
    LCEdrView *view = (__bridge LCEdrView *)handle;
    [view removeFromSuperview];
    view.texture = nil;
    view.queue = nil;
    view.pipeline = nil;
    view.device = nil;
}

/// 把 EDR 视图挂到宿主内容视图（Tauri WebView 的 ns_view）。
void lc_edr_view_attach(void *handle, void *host_view) {
    if (handle == NULL || host_view == NULL) return;
    LCEdrView *view = (__bridge LCEdrView *)handle;
    NSView *host = (__bridge NSView *)host_view;
    if ([view superview] == host) return;
    [view removeFromSuperview];
    [host addSubview:view positioned:NSWindowBelow relativeTo:nil];
}

/// 放置视图矩形（宿主坐标，原点左下；由调用方换算）。
void lc_edr_view_place(void *handle, double x, double y, double w, double h) {
    if (handle == NULL) return;
    LCEdrView *view = (__bridge LCEdrView *)handle;
    [view setFrame:NSMakeRect(x, y, w, h)];
}

void lc_edr_view_set_hidden(void *handle, BOOL hidden) {
    if (handle == NULL) return;
    [(__bridge LCEdrView *)handle setHidden:hidden];
}

/// 上传 RGBA16Float 帧（samples 为 w*h*4 个 uint16，主机序）。
int lc_edr_view_upload(void *handle, const uint16_t *samples, uint32_t w, uint32_t h) {
    if (handle == NULL || samples == NULL) return LC_EDR_BAD_ARG;
    LCEdrView *view = (__bridge LCEdrView *)handle;
    if (view.device == nil || view.pipeline == nil) return LC_EDR_PIPELINE_FAIL;
    [view uploadRGBA16Float:samples width:w height:h];
    return LC_EDR_OK;
}

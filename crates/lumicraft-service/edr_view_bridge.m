// V3-19 · 原生 EDR 呈现桥接（CAMetalLayer + RGBA16Float）。
//
// 只接收调用方已求值好的扩展线性 RGBA16Float 帧（工作白 1.0，超白 >1）与视口矩形，
// 在独立的 CAMetalLayer 上呈现；EDRMetadata 留空，由系统按显示 headroom 处理色彩。
// Metal 设备/命令/纹理/视图都留在本适配层，不经 Tauri 搬线性图。
// 失败返回稳定状态码，由调用方保留 SDR 画面。潜在和实时 headroom 取自窗口所在的屏幕。

#import <Foundation/Foundation.h>
#import <AppKit/AppKit.h>
#import <QuartzCore/QuartzCore.h>
#import <Metal/Metal.h>
#import <CoreGraphics/CoreGraphics.h>
#import <WebKit/WebKit.h>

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

double lc_edr_current_headroom(uint32_t screen_index) {
    NSArray<NSScreen *> *screens = [NSScreen screens];
    if (screen_index >= screens.count) return 1.0;
    return screens[screen_index].maximumExtendedDynamicRangeColorComponentValue;
}

double lc_edr_window_headroom(void *handle, BOOL potential) {
    NSWindow *window = (__bridge NSWindow *)handle;
    NSScreen *screen = window.screen;
    if (screen == nil) return 1.0;
    return potential ? screen.maximumPotentialExtendedDynamicRangeColorComponentValue
                     : screen.maximumExtendedDynamicRangeColorComponentValue;
}

typedef struct {
    uint32_t display_id;
    double width;
    double height;
    double scale;
    double potential_headroom;
    double current_headroom;
    char color_space[64];
    int32_t valid;
} LCDisplayInfo;

/// V4-12/9：窗口所属屏幕与配置快照（同 DPR、同 headroom 的换屏/配置变化也能被观察到）。
void lc_window_display_info(void *handle, LCDisplayInfo *out) {
    if (out == NULL) return;
    memset(out, 0, sizeof(*out));
    if (handle == NULL) return;
    NSWindow *window = (__bridge NSWindow *)handle;
    NSScreen *screen = window.screen;
    if (screen == nil) return;
    NSNumber *number = screen.deviceDescription[@"NSScreenNumber"];
    if (number == nil) return;
    out->display_id = number.unsignedIntValue;
    NSRect frame = screen.frame;
    out->width = frame.size.width;
    out->height = frame.size.height;
    out->scale = screen.backingScaleFactor;
    out->potential_headroom = 1.0;
    out->current_headroom = 1.0;
    if (@available(macOS 10.15, *)) {
        out->potential_headroom = screen.maximumPotentialExtendedDynamicRangeColorComponentValue;
        out->current_headroom = screen.maximumExtendedDynamicRangeColorComponentValue;
    }
    NSString *name = screen.colorSpace.localizedName ?: @"";
    const char *utf8 = name.UTF8String ?: "";
    strncpy(out->color_space, utf8, sizeof(out->color_space) - 1);
    out->color_space[sizeof(out->color_space) - 1] = '\0';
    out->valid = 1;
}

// EDR 视图：NSView 承载 CAMetalLayer，全屏三角形采样一张 RGBA16Float 纹理。
@interface LCEdrView : NSView
@property (nonatomic, strong) id<MTLDevice> device;
@property (nonatomic, strong) id<MTLCommandQueue> queue;
@property (nonatomic, strong) id<MTLRenderPipelineState> pipeline;
@property (nonatomic, strong) id<MTLSamplerState> sampler;
@property (nonatomic, strong) id<MTLCommandBuffer> pending;
@property (nonatomic, strong) id<MTLTexture> texture;
@end

// 预览桥：取得（retained）MTLTexture 引用；同库链接。
void *lc_preview_texture_mtl_retain(void *tex_handle);

static WKWebView *LCEdrFindWebView(NSView *root) {
    if (root == nil) return nil;
    if ([root isKindOfClass:[WKWebView class]]) return (WKWebView *)root;
    for (NSView *sub in root.subviews) {
        WKWebView *found = LCEdrFindWebView(sub);
        if (found != nil) return found;
    }
    return nil;
}

/// 网页视口 CSS 坐标 → 宿主 NSView 坐标（与照片原生层同一换算：WebView 位置）。
/// Overlay 标题栏下网页自绘顶栏，CSS 视口从 WebView 顶边开始，safeAreaInsets.top
/// 只是标题栏重叠区，不能再叠加，否则整层会下移一个标题栏高度并露出白边。
static NSRect LCEdrHostRect(NSView *host, double x, double y, double w, double h) {
    WKWebView *web = LCEdrFindWebView(host);
    NSRect webRect = (web != nil && (web == host || web.superview == host))
        ? web.frame
        : host.bounds;
    double webTopInHost = host.isFlipped
        ? webRect.origin.y
        : NSHeight(host.bounds) - (webRect.origin.y + webRect.size.height);
    double left = webRect.origin.x + x;
    double topFromHostTop = webTopInHost + y;
    double top = host.isFlipped ? topFromHostTop : NSHeight(host.bounds) - topFromHostTop - h;
    return NSMakeRect(left, top, w, h);
}

@implementation LCEdrView

- (CALayer *)makeBackingLayer {
    return [CAMetalLayer layer];
}

- (NSView *)hitTest:(NSPoint)point {
    return nil;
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
        layer.framebufferOnly = YES;
        layer.opaque = NO;
        CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceExtendedLinearSRGB);
        layer.colorspace = space;
        if (space != NULL) CGColorSpaceRelease(space);
        // 开启 EDR；EDRMetadata 留空交系统处理显示映射。
        if (@available(macOS 10.15, *)) {
            layer.wantsExtendedDynamicRangeContent = YES;
        }
        layer.contentsScale = [[NSScreen mainScreen] backingScaleFactor] ?: 1.0;
        self.queue = [dev newCommandQueue];
        self.sampler = [dev newSamplerStateWithDescriptor:[MTLSamplerDescriptor new]];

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

- (BOOL)showProbeX:(double)x y:(double)y w:(double)w h:(double)h {
    NSView *host = self.superview;
    if (host != nil) {
        [self setFrame:LCEdrHostRect(host, x, y, w, h)];
        CAMetalLayer *layer = (CAMetalLayer *)self.layer;
        layer.contentsScale = self.window.backingScaleFactor;
        layer.drawableSize = CGSizeMake(w * layer.contentsScale, h * layer.contentsScale);
    }
    self.texture = nil;
    self.hidden = NO;
    if (self.device == nil || self.window == nil) return NO;
    if (self.pending != nil && self.pending.status < MTLCommandBufferStatusCompleted) return NO;
    CAMetalLayer *layer = (CAMetalLayer *)self.layer;
    id<CAMetalDrawable> drawable = [layer nextDrawable];
    if (drawable == nil) return NO;
    MTLRenderPassDescriptor *rpd = [MTLRenderPassDescriptor renderPassDescriptor];
    rpd.colorAttachments[0].texture = drawable.texture;
    rpd.colorAttachments[0].loadAction = MTLLoadActionClear;
    rpd.colorAttachments[0].clearColor = MTLClearColorMake(0, 0, 0, 0);
    rpd.colorAttachments[0].storeAction = MTLStoreActionStore;
    id<MTLCommandBuffer> cb = [self.queue commandBuffer];
    id<MTLRenderCommandEncoder> enc = [cb renderCommandEncoderWithDescriptor:rpd];
    if (enc == nil) return NO;
    [enc endEncoding];
    [cb presentDrawable:drawable];
    [cb commit];
    self.pending = cb;
    return YES;
}

- (BOOL)presentTexture:(id<MTLTexture>)tex width:(NSUInteger)w height:(NSUInteger)h {    if (self.device == nil || self.pipeline == nil || self.window == nil) return NO;
    if (w == 0 || h == 0 || tex == nil) return NO;
    CAMetalLayer *layer = (CAMetalLayer *)self.layer;
    if (self.pending != nil && self.pending.status < MTLCommandBufferStatusCompleted) return NO;
    self.texture = tex;
    self.hidden = NO;
    id<CAMetalDrawable> drawable = [layer nextDrawable];
    if (drawable == nil) return NO;
    MTLRenderPassDescriptor *rpd = [MTLRenderPassDescriptor renderPassDescriptor];
    rpd.colorAttachments[0].texture = drawable.texture;
    rpd.colorAttachments[0].loadAction = MTLLoadActionClear;
    rpd.colorAttachments[0].clearColor = MTLClearColorMake(0, 0, 0, 0);
    rpd.colorAttachments[0].storeAction = MTLStoreActionStore;
    id<MTLCommandBuffer> cb = [self.queue commandBuffer];
    id<MTLRenderCommandEncoder> enc = [cb renderCommandEncoderWithDescriptor:rpd];
    if (enc == nil) return NO;
    [enc setRenderPipelineState:self.pipeline];
    [enc setFragmentTexture:tex atIndex:0];
    [enc setFragmentSamplerState:self.sampler atIndex:0];
    [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
    [enc endEncoding];
    [cb presentDrawable:drawable];
    [cb commit];
    self.pending = cb;
    return YES;
}

- (BOOL)uploadRGBA16Float:(const uint16_t *)bytes width:(NSUInteger)w height:(NSUInteger)h {
    if (self.device == nil || self.pipeline == nil || self.window == nil) return NO;
    if (w == 0 || h == 0 || bytes == NULL) return NO;
    MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA16Float
                                                                                  width:w height:h mipmapped:NO];
    td.usage = MTLTextureUsageShaderRead;
    // 独立显卡不支持共享纹理，改用托管模式（上传经 replaceRegion 自动同步到 GPU）。
    td.storageMode = self.device.hasUnifiedMemory ? MTLStorageModeShared : MTLStorageModeManaged;
    id<MTLTexture> tex = [self.device newTextureWithDescriptor:td];
    if (tex == nil) return NO;
    [tex replaceRegion:MTLRegionMake2D(0, 0, w, h) mipmapLevel:0 withBytes:bytes bytesPerRow:w * 8];
    return [self presentTexture:tex width:w height:h];
}

@end

/// 创建视图，返回句柄（LCEdrView*）。失败返回 NULL。
void *lc_edr_view_create(double scale) {
    NSRect frame = NSMakeRect(0, 0, 64, 64);
    LCEdrView *view = [[LCEdrView alloc] initWithFrame:frame];
    if (view == nil || view.pipeline == nil) return NULL;
    ((CAMetalLayer *)[view layer]).contentsScale = scale > 0 ? scale : 1.0;
    view.hidden = YES;
    return (__bridge_retained void *)view;
}

void lc_edr_view_destroy(void *handle) {
    if (handle == NULL) return;
    LCEdrView *view = (__bridge_transfer LCEdrView *)handle;
    if ([NSThread isMainThread]) {
        [view removeFromSuperview];
    } else {
        dispatch_async(dispatch_get_main_queue(), ^{ [view removeFromSuperview]; });
    }
}

/// 把 EDR 视图挂到宿主内容视图（Tauri WebView 的 ns_view）。
void lc_edr_view_attach(void *handle, void *host_view) {
    if (handle == NULL || host_view == NULL) return;
    LCEdrView *view = (__bridge LCEdrView *)handle;
    NSView *host = (__bridge NSView *)host_view;
    if ([view superview] == host) return;
    [view removeFromSuperview];
    [host addSubview:view positioned:NSWindowAbove relativeTo:nil];
}

/// 放置视图矩形（网页视口左上为原点，单位为点）。
void lc_edr_view_place(void *handle, double x, double y, double w, double h) {
    if (handle == NULL) return;
    LCEdrView *view = (__bridge LCEdrView *)handle;
    NSView *host = view.superview;
    if (host == nil) return;
    [view setFrame:LCEdrHostRect(host, x, y, w, h)];
    CAMetalLayer *layer = (CAMetalLayer *)view.layer;
    layer.contentsScale = view.window.backingScaleFactor;
    layer.drawableSize = CGSizeMake(w * layer.contentsScale, h * layer.contentsScale);
}

void lc_edr_view_set_hidden(void *handle, BOOL hidden) {
    if (handle == NULL) return;
    [(__bridge LCEdrView *)handle setHidden:hidden];
}

/// 透明探测层：保持视图可见让 AppKit 更新窗口当前 headroom，但不显示旧帧。
void lc_edr_view_show_probe(void *handle, double x, double y, double w, double h) {
    if (handle == NULL) return;
    [(__bridge LCEdrView *)handle showProbeX:x y:y w:w h:h];
}

/// 上传 RGBA16Float 帧（samples 为 w*h*4 个 uint16，主机序）。
int lc_edr_view_upload(void *handle, const uint16_t *samples, uint32_t w, uint32_t h) {
    if (handle == NULL || samples == NULL) return LC_EDR_BAD_ARG;
    LCEdrView *view = (__bridge LCEdrView *)handle;
    if (view.device == nil || view.pipeline == nil) return LC_EDR_PIPELINE_FAIL;
    if ([view uploadRGBA16Float:samples width:w height:h]) return LC_EDR_OK;
    [view setHidden:YES];
    return LC_EDR_UPLOAD_FAIL;
}

/// 直接呈现预览桥输出的 RGBA16Float 纹理（不新建纹理、不逐帧上传 CPU 字节）。
int lc_edr_view_present_texture(void *handle, void *preview_tex_handle) {
    if (handle == NULL || preview_tex_handle == NULL) return LC_EDR_BAD_ARG;
    void *retained = lc_preview_texture_mtl_retain(preview_tex_handle);
    if (retained == NULL) return LC_EDR_BAD_ARG;
    id<MTLTexture> tex = (__bridge_transfer id<MTLTexture>)retained;
    LCEdrView *view = (__bridge LCEdrView *)handle;
    if (view.device == nil || view.pipeline == nil) return LC_EDR_PIPELINE_FAIL;
    if ([view presentTexture:tex width:tex.width height:tex.height]) return LC_EDR_OK;
    [view setHidden:YES];
    return LC_EDR_UPLOAD_FAIL;
}

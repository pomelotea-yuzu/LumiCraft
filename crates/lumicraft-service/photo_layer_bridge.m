// V4-5.5/1.4 · 原生照片层桥接（CAMetalLayer，位于 WKWebView 下方的 SDR 照片呈现）。
//
// 网页照片区域透明时由该层显示已接纳的 RGB A8 帧（sRGB 或 Display P3）；
// 提供按需取色（从当前呈现纹理读取有界小区域，带帧身份与色域）与窗口/网页透明接缝。
// Metal 设备/纹理/管线都留在适配层，像素由调用方按帧 key 暂存并上传。失败返回状态码。

#import <AppKit/AppKit.h>
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#import <QuartzCore/QuartzCore.h>
#import <WebKit/WebKit.h>

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

enum {
    LC_PHOTO_OK = 0,
    LC_PHOTO_NO_DEVICE = 1,
    LC_PHOTO_VIEW_FAIL = 2,
    LC_PHOTO_PIPELINE_FAIL = 3,
    LC_PHOTO_BAD_ARG = 4,
    LC_PHOTO_UPLOAD_FAIL = 5,
    LC_PHOTO_SAMPLE_STALE = 6,
    LC_PHOTO_SAMPLE_RANGE = 7,
};

@interface LCPhotoView : NSView
@property (nonatomic, strong) id<MTLDevice> device;
@property (nonatomic, strong) id<MTLCommandQueue> queue;
@property (nonatomic, strong) id<MTLRenderPipelineState> pipeline;
@property (nonatomic, strong) id<MTLSamplerState> sampler;
@property (nonatomic, strong) id<MTLTexture> texture;
@property (nonatomic, copy) NSString *textureKey;
@property (nonatomic, assign) uint32_t texWidth;
@property (nonatomic, assign) uint32_t texHeight;
@property (nonatomic, assign) int colorSpaceKind; // 0 = sRGB, 1 = Display P3
@property (nonatomic, strong) id<MTLCommandBuffer> pending;
@end

@implementation LCPhotoView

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
        layer.pixelFormat = MTLPixelFormatRGBA8Unorm;
        layer.framebufferOnly = YES;
        layer.opaque = NO;
        layer.contentsScale = [[NSScreen mainScreen] backingScaleFactor] ?: 1.0;
        self.queue = [dev newCommandQueue];
        MTLSamplerDescriptor *sd = [MTLSamplerDescriptor new];
        sd.minFilter = MTLSamplerMinMagFilterLinear;
        sd.magFilter = MTLSamplerMinMagFilterLinear;
        sd.sAddressMode = MTLSamplerAddressModeClampToEdge;
        sd.tAddressMode = MTLSamplerAddressModeClampToEdge;
        self.sampler = [dev newSamplerStateWithDescriptor:sd];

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
        desc.colorAttachments[0].pixelFormat = MTLPixelFormatRGBA8Unorm;
        desc.colorAttachments[0].blendingEnabled = YES;
        desc.colorAttachments[0].sourceRGBBlendFactor = MTLBlendFactorSourceAlpha;
        desc.colorAttachments[0].destinationRGBBlendFactor = MTLBlendFactorOneMinusSourceAlpha;
        desc.colorAttachments[0].sourceAlphaBlendFactor = MTLBlendFactorOne;
        desc.colorAttachments[0].destinationAlphaBlendFactor = MTLBlendFactorOneMinusSourceAlpha;
        desc.colorAttachments[0].writeMask = MTLColorWriteMaskAll;
        self.pipeline = [dev newRenderPipelineStateWithDescriptor:desc error:&err];
    }
    return self;
}

@end

static WKWebView *LCFindWebView(NSView *root) {
    if (root == nil) return nil;
    if ([root isKindOfClass:[WKWebView class]]) return (WKWebView *)root;
    for (NSView *sub in root.subviews) {
        WKWebView *found = LCFindWebView(sub);
        if (found != nil) return found;
    }
    return nil;
}

void *lc_photo_view_create(double scale) {
    LCPhotoView *view = [[LCPhotoView alloc] initWithFrame:NSMakeRect(0, 0, 64, 64)];
    if (view == nil || view.pipeline == nil) return NULL;
    CAMetalLayer *layer = (CAMetalLayer *)[view layer];
    layer.contentsScale = scale > 0 ? scale : 1.0;
    view.hidden = YES;
    return (__bridge_retained void *)view;
}

void lc_photo_view_destroy(void *handle) {
    if (handle == NULL) return;
    LCPhotoView *view = (__bridge_transfer LCPhotoView *)handle;
    if ([NSThread isMainThread]) {
        [view removeFromSuperview];
    } else {
        dispatch_async(dispatch_get_main_queue(), ^{ [view removeFromSuperview]; });
    }
}

/// 挂到宿主的 WKWebView 下方（无 WebView 时放最底层）。
void lc_photo_view_attach_below(void *handle, void *host_view) {
    if (handle == NULL || host_view == NULL) return;
    LCPhotoView *view = (__bridge LCPhotoView *)handle;
    NSView *host = (__bridge NSView *)host_view;
    WKWebView *web = LCFindWebView(host);
    if ([view superview] == host && web != nil) return;
    [view removeFromSuperview];
    if (web != nil && [web superview] == host) {
        [host addSubview:view positioned:NSWindowBelow relativeTo:web];
    } else {
        [host addSubview:view positioned:NSWindowBelow relativeTo:nil];
    }
}

/// 让 WebView 透明（网页透明区域露出下方原生层/窗口底色）；返回 0 成功。
int lc_photo_make_webview_transparent(void *host_view) {
    if (host_view == NULL) return LC_PHOTO_BAD_ARG;
    NSView *host = (__bridge NSView *)host_view;
    WKWebView *web = LCFindWebView(host);
    if (web == nil) return LC_PHOTO_VIEW_FAIL;
    @try {
        [web setValue:@NO forKey:@"drawsBackground"];
    } @catch (NSException *exception) {
        return LC_PHOTO_VIEW_FAIL;
    }
    if (@available(macOS 12.0, *)) {
        web.underPageBackgroundColor = [NSColor clearColor];
    }
    web.wantsLayer = YES;
    web.layer.backgroundColor = [NSColor clearColor].CGColor;
    return LC_PHOTO_OK;
}

/// 宿主视图底色：原生照片层在 WKWebView 下方，网页画布透明处先露出宿主底色。
/// Overlay 标题栏下顶栏由网页自绘且不透明，设置宿主底色不会再染到标题栏；
/// 画布重建/层切换的透明间隙显示画布色，而不是窗口默认白底（边沿闪烁）。
void lc_photo_set_window_background(void *host_view, double r, double g, double b) {
    if (host_view == NULL) return;
    NSView *host = (__bridge NSView *)host_view;
    host.wantsLayer = YES;
    if (host.layer == nil) return;
    // 逐帧呈现都会带同一个画布底色，同色同宿主不重复换层背景。
    uint32_t rgb = ((uint32_t)(r * 255.0 + 0.5) << 16)
                 | ((uint32_t)(g * 255.0 + 0.5) << 8)
                 | (uint32_t)(b * 255.0 + 0.5);
    static __weak NSView *lastHost = nil;
    static uint32_t lastRGB = 0;
    if (lastHost == host && lastRGB == rgb) return;
    lastHost = host;
    lastRGB = rgb;
    host.layer.backgroundColor = [NSColor colorWithSRGBRed:r green:g blue:b alpha:1.0].CGColor;
}

void lc_photo_view_place(void *handle, double x, double y, double w, double h) {
    if (handle == NULL) return;
    LCPhotoView *view = (__bridge LCPhotoView *)handle;
    NSView *host = view.superview;
    if (host == nil) return;
    // x/y 来自网页视口的 CSS 坐标，以 WKWebView 左上角为原点；宿主的 bounds 可能包含
    // 标题栏或 WebView 内缩，必须先换算到宿主坐标，否则整层会偏移并露出窗口底色。
    // Overlay 标题栏下网页自绘顶栏，CSS 视口从 WebView 顶边开始，safeAreaInsets.top
    // 只是标题栏重叠区，不能再叠加，否则整层会下移一个标题栏高度并露出白边。
    WKWebView *web = LCFindWebView(host);
    NSRect webRect = (web != nil && (web == host || web.superview == host))
        ? web.frame
        : host.bounds;
    double webTopInHost = host.isFlipped
        ? webRect.origin.y
        : NSHeight(host.bounds) - (webRect.origin.y + webRect.size.height);
    double left = webRect.origin.x + x;
    double topFromHostTop = webTopInHost + y;
    double top = host.isFlipped ? topFromHostTop : NSHeight(host.bounds) - topFromHostTop - h;
    [view setFrame:NSMakeRect(left, top, w, h)];
    if (getenv("LUMICRAFT_PHOTO_DEBUG") != NULL) {
        NSRect hf = host.frame;
        NSRect hb = host.bounds;
        NSRect wf = web != nil ? web.frame : NSZeroRect;
        NSRect wb = web != nil ? web.bounds : NSZeroRect;
        fprintf(stderr,
                "photo_place host=%s hf=(%.1f,%.1f,%.1f,%.1f) hb=(%.1f,%.1f,%.1f,%.1f) hflip=%d "
                "web=%s wf=(%.1f,%.1f,%.1f,%.1f) wb=(%.1f,%.1f,%.1f,%.1f) wflip=%d "
                "in=(%.1f,%.1f,%.1f,%.1f) out=(%.1f,%.1f,%.1f,%.1f)\n",
                host.className.UTF8String,
                hf.origin.x, hf.origin.y, hf.size.width, hf.size.height,
                hb.origin.x, hb.origin.y, hb.size.width, hb.size.height,
                host.isFlipped,
                web != nil ? web.className.UTF8String : "nil",
                wf.origin.x, wf.origin.y, wf.size.width, wf.size.height,
                wb.origin.x, wb.origin.y, wb.size.width, wb.size.height,
                web != nil ? web.isFlipped : 0,
                x, y, w, h, left, top, w, h);
    }
    CAMetalLayer *layer = (CAMetalLayer *)[view layer];
    double scale = view.window.backingScaleFactor;
    if (scale <= 0) scale = 1.0;
    layer.contentsScale = scale;
    layer.drawableSize = CGSizeMake(w * scale, h * scale);
}

void lc_photo_view_set_hidden(void *handle, int hidden) {
    if (handle == NULL) return;
    [(__bridge LCPhotoView *)handle setHidden:hidden != 0];
}

/// 上传并呈现一帧 RGBA8（display 色域字节）：key 为帧身份（如 preview:seq）。
int lc_photo_view_present(void *handle, const char *key, const uint8_t *rgba, uint32_t w, uint32_t h, int color_space_kind) {
    if (handle == NULL || key == NULL || rgba == NULL || w == 0 || h == 0) return LC_PHOTO_BAD_ARG;
    LCPhotoView *view = (__bridge LCPhotoView *)handle;
    if (view.device == nil || view.pipeline == nil) return LC_PHOTO_PIPELINE_FAIL;
    if (view.window == nil) return LC_PHOTO_VIEW_FAIL;
    CAMetalLayer *layer = (CAMetalLayer *)[view layer];
    if (view.texture == nil || view.texWidth != w || view.texHeight != h) {
        MTLTextureDescriptor *td = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatRGBA8Unorm
                                                                                      width:w height:h mipmapped:NO];
        td.usage = MTLTextureUsageShaderRead;
        // 独立显卡不支持共享纹理，改用托管模式（上传经 replaceRegion 自动同步到 GPU）。
        td.storageMode = view.device.hasUnifiedMemory ? MTLStorageModeShared : MTLStorageModeManaged;
        view.texture = [view.device newTextureWithDescriptor:td];
        if (view.texture == nil) return LC_PHOTO_UPLOAD_FAIL;
        view.texWidth = w;
        view.texHeight = h;
    }
    [view.texture replaceRegion:MTLRegionMake2D(0, 0, w, h) mipmapLevel:0 withBytes:rgba bytesPerRow:(NSUInteger)w * 4];
    view.textureKey = [NSString stringWithUTF8String:key];
    view.colorSpaceKind = color_space_kind;
    layer.colorspace = (color_space_kind == 1) ? CGColorSpaceCreateWithName(kCGColorSpaceDisplayP3)
                                                : CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    view.hidden = NO;
    // 上一帧未完成时先等其呈现，避免 drawable 池耗尽导致 nextDrawable 空而误判原生层不可用。
    if (view.pending != nil && view.pending.status < MTLCommandBufferStatusCompleted) {
        [view.pending waitUntilCompleted];
    }
    id<CAMetalDrawable> drawable = [layer nextDrawable];
    if (drawable == nil) return LC_PHOTO_UPLOAD_FAIL;
    MTLRenderPassDescriptor *rpd = [MTLRenderPassDescriptor renderPassDescriptor];
    rpd.colorAttachments[0].texture = drawable.texture;
    rpd.colorAttachments[0].loadAction = MTLLoadActionClear;
    rpd.colorAttachments[0].clearColor = MTLClearColorMake(0, 0, 0, 0);
    rpd.colorAttachments[0].storeAction = MTLStoreActionStore;
    id<MTLCommandBuffer> cb = [view.queue commandBuffer];
    id<MTLRenderCommandEncoder> enc = [cb renderCommandEncoderWithDescriptor:rpd];
    if (enc == nil) return LC_PHOTO_UPLOAD_FAIL;
    [enc setRenderPipelineState:view.pipeline];
    [enc setFragmentTexture:view.texture atIndex:0];
    [enc setFragmentSamplerState:view.sampler atIndex:0];
    [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
    [enc endEncoding];
    [cb presentDrawable:drawable];
    [cb commit];
    view.pending = cb;
    return LC_PHOTO_OK;
}

/// 从当前呈现纹理按需取小区域（帧像素坐标），帧身份不符返回 STALE。
/// 输出缓冲须至少 w*h*4 字节；返回 0 时 out_w/out_h/out_space 写实际值。
int lc_photo_view_sample(void *handle, const char *key, uint32_t x, uint32_t y, uint32_t w, uint32_t h,
                         uint8_t *out, uint32_t *out_w, uint32_t *out_h, int *out_space) {
    if (handle == NULL || key == NULL || out == NULL || w == 0 || h == 0 || w * h > 4096) return LC_PHOTO_BAD_ARG;
    LCPhotoView *view = (__bridge LCPhotoView *)handle;
    if (view.texture == nil || view.textureKey == nil) return LC_PHOTO_SAMPLE_STALE;
    if (![view.textureKey isEqualToString:[NSString stringWithUTF8String:key]]) return LC_PHOTO_SAMPLE_STALE;
    if (x + w > view.texWidth || y + h > view.texHeight) return LC_PHOTO_SAMPLE_RANGE;
    [view.texture getBytes:out bytesPerRow:(NSUInteger)w * 4
               fromRegion:MTLRegionMake2D(x, y, w, h) mipmapLevel:0];
    if (out_w != NULL) *out_w = w;
    if (out_h != NULL) *out_h = h;
    if (out_space != NULL) *out_space = view.colorSpaceKind;
    return LC_PHOTO_OK;
}

/// 当前呈现帧的 key（诊断/核对用）；无则返回空串。
const char *lc_photo_view_current_key(void *handle) {
    if (handle == NULL) return "";
    LCPhotoView *view = (__bridge LCPhotoView *)handle;
    if (view.textureKey == nil) return "";
    return [view.textureKey UTF8String];
}

extern void *lc_preview_texture_mtl_retain(void *tex_handle);
extern void lc_preview_texture_mtl_release(void *ref);

/// 直接呈现 GPU 显示纹理（RGBA8Unorm，已在设备侧完成 sRGB/P3 转换），不经 CPU 上传。
int lc_photo_view_present_gpu(void *handle, const char *key, void *preview_tex_handle,
                              uint32_t w, uint32_t h, int color_space_kind) {
    if (handle == NULL || key == NULL || preview_tex_handle == NULL || w == 0 || h == 0) return LC_PHOTO_BAD_ARG;
    LCPhotoView *view = (__bridge LCPhotoView *)handle;
    if (view.device == nil || view.pipeline == nil) return LC_PHOTO_PIPELINE_FAIL;
    if (view.window == nil) return LC_PHOTO_VIEW_FAIL;
    void *ref = lc_preview_texture_mtl_retain(preview_tex_handle);
    if (ref == NULL) return LC_PHOTO_UPLOAD_FAIL;
    id<MTLTexture> tex = (__bridge id<MTLTexture>)ref;
    if (tex.width != w || tex.height != h) {
        lc_preview_texture_mtl_release(ref);
        return LC_PHOTO_BAD_ARG;
    }
    view.texture = tex;
    view.texWidth = w;
    view.texHeight = h;
    view.textureKey = [NSString stringWithUTF8String:key];
    view.colorSpaceKind = color_space_kind;
    CAMetalLayer *layer = (CAMetalLayer *)[view layer];
    layer.colorspace = (color_space_kind == 1) ? CGColorSpaceCreateWithName(kCGColorSpaceDisplayP3)
                                                : CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    view.hidden = NO;
    if (view.pending != nil && view.pending.status < MTLCommandBufferStatusCompleted) {
        [view.pending waitUntilCompleted];
    }
    id<CAMetalDrawable> drawable = [layer nextDrawable];
    if (drawable == nil) {
        lc_preview_texture_mtl_release(ref);
        return LC_PHOTO_UPLOAD_FAIL;
    }
    MTLRenderPassDescriptor *rpd = [MTLRenderPassDescriptor renderPassDescriptor];
    rpd.colorAttachments[0].texture = drawable.texture;
    rpd.colorAttachments[0].loadAction = MTLLoadActionClear;
    rpd.colorAttachments[0].clearColor = MTLClearColorMake(0, 0, 0, 0);
    rpd.colorAttachments[0].storeAction = MTLStoreActionStore;
    id<MTLCommandBuffer> cb = [view.queue commandBuffer];
    id<MTLRenderCommandEncoder> enc = [cb renderCommandEncoderWithDescriptor:rpd];
    if (enc == nil) {
        lc_preview_texture_mtl_release(ref);
        return LC_PHOTO_UPLOAD_FAIL;
    }
    [enc setRenderPipelineState:view.pipeline];
    [enc setFragmentTexture:view.texture atIndex:0];
    [enc setFragmentSamplerState:view.sampler atIndex:0];
    [enc drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
    [enc endEncoding];
    [cb presentDrawable:drawable];
    [cb commit];
    view.pending = cb;
    lc_preview_texture_mtl_release(ref);
    return LC_PHOTO_OK;
}

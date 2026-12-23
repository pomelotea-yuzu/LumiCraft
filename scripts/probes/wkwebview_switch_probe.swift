// V4-01/3.2 · 独立 WKWebView 宿主：用本轮正式组件与固定回执核对切换测量样本。
//
// 用法：
//   swiftc scripts/probes/wkwebview_switch_probe.swift -o /tmp/wkwebview_switch_probe
//   /tmp/wkwebview_switch_probe <本轮正式 frontend 目录> <输出 JSON 路径>
//
// 宿主以自定义 v401:// 协议提供正式目录，注入固定 IPC 回执，复用正式
// switch_metrics / panel_lifecycle / panel / color_mix_panel / hdr_controls 模块，
// 核对同图重绘、无绘制、换片、失败或超时、被取代以及诊断显式启用边界。

import Foundation
import WebKit

let args = CommandLine.arguments
guard args.count == 3 else {
    fputs("usage: wkwebview_switch_probe <frontend-dir> <output-json>\n", stderr)
    exit(2)
}
let frontendDir = URL(fileURLWithPath: args[1], isDirectory: true)
let outputPath = URL(fileURLWithPath: args[2])
guard FileManager.default.fileExists(atPath: frontendDir.appendingPathComponent("shared/switch_metrics.js").path) else {
    fputs("缺少正式切换测量模块：\(frontendDir.path)\n", stderr)
    exit(2)
}

let mock = """
(function () {
  window.__V401_CONSOLE__ = [];
  window.addEventListener('error', e => window.__V401_CONSOLE__.push('error: ' + (e.message || e.type)));
  window.addEventListener('unhandledrejection', e => window.__V401_CONSOLE__.push('reject: ' + String(e.reason)));
  const origError = console.error;
  console.error = function (...a) { window.__V401_CONSOLE__.push(a.map(String).join(' ')); origError.apply(console, a); };
  const fixedSpec = {
    groups: [{ id: "1", label: "基础", items: [
      { key: "exposure_ev", label: "曝光", min: -2, max: 2, step: 0.01, default: 0, applicable: true },
      { key: "contrast", label: "对比度", min: -1, max: 1, step: 0.01, default: 0, applicable: true }
    ]}],
    local: [], maskParams: [],
  };
  window.__TAURI_INTERNALS__ = {
    transformCallback: (fn) => fn,
    async invoke(cmd) {
      if (cmd === 'prod_panel_specs') return fixedSpec;
      return { ok: true };
    },
  };
})();
"""

let page = """
<!doctype html><meta charset="utf-8"><title>v4-01 switch probe</title>
<script>window.__V401_BOOT__ = 1;</script>
<script type="module">
import { createSwitchDiagnostics, diagnosticsEnabled } from './shared/switch_metrics.js';
import { createPanelRebuild } from './shell/panel_lifecycle.js';
import { createPanel, panelModel } from './shared/panel.js';
import { createColorMixPanel } from './develop/color_mix_panel.js';
import { createHdrControls } from './develop/hdr_controls.js';

const result = { enabled: false, defaultEnabled: diagnosticsEnabled({}), samples: [], errors: [] };
try {
  // 诊断仅本次显式启用时写入
  const d = createSwitchDiagnostics({ enabled: diagnosticsEnabled({ search: '?diagnostics=1' }), maxRecords: 50 });
  result.enabled = d.enabled;
  const rebuild = createPanelRebuild();
  const win = window;
  const doc = document;

  async function buildPanel(identity) {
    const candidate = rebuild.begin(identity);
    const spec = await window.__TAURI_INTERNALS__.invoke('prod_panel_specs');
    const model = panelModel(spec);
    const panel = createPanel(doc, model, {
      onBind: () => { const fn = () => {}; win.addEventListener('blur', fn); return () => win.removeEventListener('blur', fn); },
    });
    const mix = createColorMixPanel(doc, {
      onBind: () => { const fn = () => {}; win.addEventListener('blur', fn); return () => win.removeEventListener('blur', fn); },
    });
    const hdr = createHdrControls(doc, {}, win);
    candidate.scope.add(() => panel.dispose());
    candidate.scope.add(() => mix.dispose());
    candidate.scope.add(() => hdr.dispose());
    return candidate;
  }

  // 1) 同图重绘：面板可操作 + 正确画面绘制
  {
    const identity = { activation: 1, sourceId: 'p1' };
    const op = d.beginOperation({ kind: 'tool-switch', photoId: 'p1', activation: 1, requestId: null, timeoutMs: 2000 });
    const c = await buildPanel(identity);
    rebuild.commit(c, { identity, mount() {} });
    d.markPanelReady(op);
    d.markCanvasDrawn(op, { photoId: 'p1', activation: 1, requestId: '11' });
    d.finish(op, 'ok');
    const r = d.snapshot().records.find(x => x.opId === op);
    result.samples.push({ name: 'same-photo-redraw', panelReady: r.panelReadyMs, canvasDrawn: r.canvasDrawnMs, status: r.status });
  }
  // 2) 无画面更新
  {
    const identity = { activation: 1, sourceId: 'p1' };
    const op = d.beginOperation({ kind: 'panel-rebuild', photoId: 'p1', activation: 1 });
    const c = await buildPanel(identity);
    rebuild.commit(c, { identity, mount() {} });
    d.markPanelReady(op);
    d.markNoCanvasUpdate(op);
    d.finish(op, 'ok');
    const r = d.snapshot().records.find(x => x.opId === op);
    result.samples.push({ name: 'no-canvas-update', panelReady: r.panelReadyMs, canvasApplicable: r.canvasApplicable, status: r.status });
  }
  // 3) 换片并按照片身份/激活配对，迟到旧帧被拒
  {
    const identity = { activation: 2, sourceId: 'p2' };
    const op = d.beginOperation({ kind: 'photo-switch', photoId: 'p2', activation: 2, timeoutMs: 2000 });
    const c = await buildPanel(identity);
    rebuild.commit(c, { identity, mount() {} });
    d.markPanelReady(op);
    const staleRejected = d.markCanvasDrawn(op, { photoId: 'p1', activation: 1 }) === false;
    d.markCanvasDrawn(op, { photoId: 'p2', activation: 2, requestId: '21' });
    d.finish(op, 'ok');
    const r = d.snapshot().records.find(x => x.opId === op);
    result.samples.push({ name: 'photo-switch', panelReady: r.panelReadyMs, canvasDrawn: r.canvasDrawnMs, staleRejected, photoId: r.photoId, status: r.status });
  }
  // 4) 失败与超时分别记录
  {
    const opFail = d.beginOperation({ kind: 'photo-switch', photoId: 'p3', activation: 3 });
    d.finish(opFail, 'failed');
    const opTimeout = d.beginOperation({ kind: 'photo-switch', photoId: 'p4', activation: 4, timeoutMs: 20 });
    await new Promise(r => setTimeout(r, 45));
    const r1 = d.snapshot().records.find(x => x.opId === opFail);
    const r2 = d.snapshot().records.find(x => x.opId === opTimeout);
    result.samples.push({ name: 'failed', status: r1.status, canvasDrawn: r1.canvasDrawnMs });
    result.samples.push({ name: 'timeout', status: r2.status, canvasDrawn: r2.canvasDrawnMs });
  }
  // 5) 被后续操作取代
  {
    const opOld = d.beginOperation({ kind: 'photo-switch', photoId: 'p5', activation: 5 });
    d.beginOperation({ kind: 'photo-switch', photoId: 'p6', activation: 6 });
    const r = d.snapshot().records.find(x => x.opId === opOld);
    result.samples.push({ name: 'superseded', status: r.status, photoId: r.photoId });
  }
  result.counts = d.snapshot().counts;
  result.listeners = { blur: win.__V401_LISTENERS_BLUR__ ?? null };
  result.boundaries = d.snapshot().boundaries;
} catch (err) {
  result.errors.push(String(err && err.stack || err));
}
window.__V401_RESULT__ = result;
</script>
"""

final class LocalSchemeHandler: NSObject, WKURLSchemeHandler {
    let root: URL
    let probePage: Data
    init(root: URL, probePage: String) {
        self.root = root
        self.probePage = Data(probePage.utf8)
    }
    func webView(_ webView: WKWebView, start urlSchemeTask: WKURLSchemeTask) {
        guard let url = urlSchemeTask.request.url else { return }
        let rel = url.path.hasPrefix("/") ? String(url.path.dropFirst()) : url.path
        let data: Data
        let mime: String
        if rel == "__probe__.html" {
            data = probePage
            mime = "text/html; charset=utf-8"
        } else {
            guard let read = try? Data(contentsOf: root.appendingPathComponent(rel)) else {
                urlSchemeTask.didFailWithError(NSError(domain: "v401", code: 404))
                return
            }
            data = read
            mime = rel.hasSuffix(".js") ? "text/javascript; charset=utf-8" : "text/html; charset=utf-8"
        }
        let response = HTTPURLResponse(url: url, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: ["Content-Type": mime])!
        urlSchemeTask.didReceive(response)
        urlSchemeTask.didReceive(data)
        urlSchemeTask.didFinish()
    }
    func webView(_ webView: WKWebView, stop urlSchemeTask: WKURLSchemeTask) {}
}

final class Delegate: NSObject, WKNavigationDelegate {
    let onFinish: () -> Void
    init(onFinish: @escaping () -> Void) { self.onFinish = onFinish }
    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) { onFinish() }
    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        fputs("navigation failed: \(error)\n", stderr)
        onFinish()
    }
}

let config = WKWebViewConfiguration()
let content = WKUserContentController()
content.addUserScript(WKUserScript(source: mock, injectionTime: .atDocumentStart, forMainFrameOnly: true))
config.userContentController = content
config.setURLSchemeHandler(LocalSchemeHandler(root: frontendDir, probePage: page), forURLScheme: "v401")
let webview = WKWebView(frame: CGRect(x: 0, y: 0, width: 800, height: 600), configuration: config)

var finished = false
let delegate = Delegate { finished = true }
webview.navigationDelegate = delegate
webview.load(URLRequest(url: URL(string: "v401://frontend/__probe__.html")!))

let deadline = Date().addingTimeInterval(15)
var output: String? = nil
var pendingEval = false
while Date() < deadline {
    if finished && !pendingEval {
        pendingEval = true
        webview.evaluateJavaScript("window.__V401_RESULT__ ? JSON.stringify(window.__V401_RESULT__) : null") { value, error in
            if error == nil { output = value as? String }
            pendingEval = false
        }
    }
    if output != nil { break }
    RunLoop.main.run(until: Date().addingTimeInterval(0.05))
}
guard let json = output else {
    fputs("timeout waiting for WKWebView switch probe\n", stderr)
    exit(1)
}
try? json.write(to: outputPath, atomically: true, encoding: .utf8)
print(json)
let ok = json.contains("\"enabled\":true")
    && json.contains("\"defaultEnabled\":false")
    && json.contains("\"staleRejected\":true")
    && json.contains("\"name\":\"timeout\"")
    && json.contains("\"name\":\"superseded\"")
    && json.contains("\"errors\":[]")
exit(ok ? 0 : 1)

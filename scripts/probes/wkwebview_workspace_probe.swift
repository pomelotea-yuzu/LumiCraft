// V4-05/1.3 · 本机 WKWebView 累积切换探针：正式组件 + 固定回执。
//
// 用法：
//   swiftc scripts/probes/wkwebview_workspace_probe.swift -o /tmp/wkwebview_workspace_probe
//   /tmp/wkwebview_workspace_probe <正式 frontend 目录> <输出 JSON>
//
// 覆盖：选片↔修图往返（建/拆右栏）、连续换片（30 次换身份重建）、展开光色（建光色控件）。
// 每次记录面板可操作、画面绘制（固定回执）、在途请求、window/document 与元素监听数、DOM 节点数。

import Foundation
import WebKit

let args = CommandLine.arguments
guard args.count == 3 else {
    fputs("usage: wkwebview_workspace_probe <frontend-dir> <output-json>\n", stderr)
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
  const stats = window.__V405__ = {
    listeners: { total: 0, window: 0, document: 0, types: {} },
    inflight: 0, maxInflight: 0, calls: {},
  };
  const origAdd = EventTarget.prototype.addEventListener;
  const origRemove = EventTarget.prototype.removeEventListener;
  function count(delta, target, type) {
    stats.listeners.total += delta;
    const scope = target === window ? 'win:' : target === document ? 'doc:' : 'el:';
    if (target === window) stats.listeners.window += delta;
    if (target === document) stats.listeners.document += delta;
    const key = scope + String(type);
    stats.listeners.types[key] = (stats.listeners.types[key] || 0) + delta;
  }
  EventTarget.prototype.addEventListener = function (type, listener, options) {
    count(1, this, type);
    return origAdd.call(this, type, listener, options);
  };
  EventTarget.prototype.removeEventListener = function (type, listener, options) {
    count(-1, this, type);
    return origRemove.call(this, type, listener, options);
  };
  const fixedSpec = {
    groups: [{ id: "1", label: "基础与光调", items: [
      { key: "exposure.ev", label: "曝光", min: -5, max: 5, step: 0.05, default: 0, applicable: true },
      { key: "contrast", label: "对比度", min: -1, max: 1, step: 0.01, default: 0, applicable: true },
    ] }],
    local: [], maskParams: [],
  };
  window.__TAURI_INTERNALS__ = {
    transformCallback: (fn) => fn,
    async invoke(cmd, data) {
      stats.calls[cmd] = (stats.calls[cmd] || 0) + 1;
      if (cmd === 'prod_panel_specs') return fixedSpec;
      stats.inflight += 1;
      if (stats.inflight > stats.maxInflight) stats.maxInflight = stats.inflight;
      await Promise.resolve();
      stats.inflight -= 1;
      return { ok: true };
    },
  };
})();
"""

let page = """
<!doctype html><meta charset="utf-8"><title>v4-05 workspace probe</title>
<div id="probe-root"><div id="adjust-slot"></div><div id="mix-slot"></div><div id="lc-slot"></div><div id="hdr-slot"></div></div>
<script type="module">
const result = { enabled: false, defaultEnabled: false, samples: [], snapshots: [], errors: [] };
window.addEventListener('error', (e) => result.errors.push('error: ' + (e.message || e.type)));
window.addEventListener('unhandledrejection', (e) => result.errors.push('reject: ' + String(e.reason)));
let createSwitchDiagnostics, diagnosticsEnabled, createPanelRebuild, createPanel, panelModel, createColorMixPanel, createHdrControls, createLightColorControls;
try {
  ({ createSwitchDiagnostics, diagnosticsEnabled } = await import('./shared/switch_metrics.js'));
  ({ createPanelRebuild } = await import('./shell/panel_lifecycle.js'));
  ({ createPanel, panelModel } = await import('./shared/panel.js'));
  ({ createColorMixPanel } = await import('./develop/color_mix_panel.js'));
  ({ createHdrControls } = await import('./develop/hdr_controls.js'));
  ({ createLightColorControls } = await import('./develop/light_color_controls.js'));
} catch (err) {
  result.errors.push('import: ' + String(err && err.stack || err));
  window.__V405_RESULT__ = result;
  throw err;
}
result.defaultEnabled = diagnosticsEnabled({});
const d = createSwitchDiagnostics({ enabled: diagnosticsEnabled({ search: '?diagnostics=1' }), maxRecords: 500 });
const rebuild = createPanelRebuild();
let currentScope = null;
let currentRoots = [];
const adjustSlot = document.getElementById('adjust-slot');
const mixSlot = document.getElementById('mix-slot');
const lcSlot = document.getElementById('lc-slot');
const hdrSlot = document.getElementById('hdr-slot');
result.enabled = d.enabled;

function snap(label) {
  const s = window.__V405__;
  const el = document.getElementsByTagName('*').length;
  result.snapshots.push({
    label,
    listeners: JSON.parse(JSON.stringify(s.listeners)),
    inflight: s.inflight, maxInflight: s.maxInflight,
    domNodes: el,
    ops: d.snapshot().counts,
    calls: { ...s.calls },
  });
}
function clearMount() {
  for (const slot of [adjustSlot, mixSlot, lcSlot, hdrSlot]) slot.replaceChildren();
  currentRoots = [];
}
function bindFake() {
  const fn = () => {};
  window.addEventListener('blur', fn);
  return () => window.removeEventListener('blur', fn);
}
async function buildPanel(identity) {
  const candidate = rebuild.begin(identity);
  const spec = await window.__TAURI_INTERNALS__.invoke('prod_panel_specs');
  const model = panelModel(spec);
  const panel = createPanel(document, model, { onBind: () => bindFake() });
  const mix = createColorMixPanel(document, { onBind: () => bindFake() });
  const hdr = createHdrControls(document, {}, window);
  const light = createLightColorControls(document, {});
  candidate.scope.add(() => panel.dispose());
  candidate.scope.add(() => mix.dispose());
  candidate.scope.add(() => hdr.dispose());
  return { candidate, panel, mix, hdr, light };
}
const tick = () => Promise.resolve();

async function roundTrip() {
  for (let i = 0; i < 10; i++) {
    window.__V405_PROGRESS__ = 'round-' + i;
    const identity = { activation: i + 1, sourceId: 'photo-' + (i % 3) };
    const op = d.beginOperation({ kind: 'photo-switch', photoId: identity.sourceId, activation: identity.activation, timeoutMs: 2000 });
    const built = await buildPanel(identity);
    rebuild.commit(built.candidate, {
      identity,
      mount() {
        currentScope = built.candidate.scope;
        adapters.current = built;
        adjustSlot.replaceChildren(built.panel.root);
        mixSlot.replaceChildren(built.mix.root);
        lcSlot.replaceChildren(built.light.root);
        hdrSlot.replaceChildren(built.hdr.root);
      },
    });
    d.markPanelReady(op);
    await tick();
    d.markCanvasDrawn(op, { photoId: identity.sourceId, activation: identity.activation, requestId: String(100 + i) });
    d.finish(op, 'ok');
    const r = d.snapshot().records.find((x) => x.opId === op);
    const s = window.__V405__;
    window.__V405_DBG_SAMPLES__ = (window.__V405_DBG_SAMPLES__ || 0) + 1;
    result.samples.push({
      phase: 'round-trip-enter', index: i, status: r.status,
      panelReadyMs: round2(r.panelReadyMs), canvasDrawnMs: round2(r.canvasDrawnMs),
      windowListeners: s.listeners.window, totalListeners: s.listeners.total,
      domNodes: document.getElementsByTagName('*').length, inflight: s.inflight,
    });
    // 回到选片网格：释放当前栏与挂载。
    clearMount();
    currentScope?.dispose();
    currentScope = null;
    if (i === 0 || i === 4 || i === 9) snap('round-trip-back-' + i);
  }
}
const adapters = { current: null };
function round2(v) { return v == null ? null : Math.round(v * 100) / 100; }

async function continuousSwitch() {
  for (let i = 0; i < 30; i++) {
    window.__V405_PROGRESS__ = 'cont-' + i;
    const identity = { activation: 100 + i, sourceId: 'photo-' + i };
    const op = d.beginOperation({ kind: 'photo-switch', photoId: identity.sourceId, activation: identity.activation, timeoutMs: 2000 });
    const built = await buildPanel(identity);
    rebuild.commit(built.candidate, {
      identity,
      mount() {
        currentScope = built.candidate.scope;
        adjustSlot.replaceChildren(built.panel.root);
        mixSlot.replaceChildren(built.mix.root);
        lcSlot.replaceChildren(built.light.root);
        hdrSlot.replaceChildren(built.hdr.root);
      },
    });
    d.markPanelReady(op);
    await tick();
    d.markCanvasDrawn(op, { photoId: identity.sourceId, activation: identity.activation, requestId: String(200 + i) });
    d.finish(op, 'ok');
    const r = d.snapshot().records.find((x) => x.opId === op);
    const s = window.__V405__;
    result.samples.push({
      phase: 'continuous-switch', index: i, status: r.status,
      panelReadyMs: round2(r.panelReadyMs), canvasDrawnMs: round2(r.canvasDrawnMs),
      windowListeners: s.listeners.window, totalListeners: s.listeners.total,
      domNodes: document.getElementsByTagName('*').length, inflight: s.inflight,
    });
    if (i === 0 || i === 9 || i === 19 || i === 29) snap('continuous-' + i);
  }
}

async function expandLightColor() {
  for (let i = 0; i < 12; i++) {
    window.__V405_PROGRESS__ = 'lc-' + i;
    const identity = { activation: 500 + i, sourceId: 'photo-lc-' + i };
    const op = d.beginOperation({ kind: 'tool-switch', photoId: identity.sourceId, activation: identity.activation, timeoutMs: 2000 });
    const built = await buildPanel(identity);
    rebuild.commit(built.candidate, {
      identity,
      mount() {
        currentScope = built.candidate.scope;
        adapters.current = built;
        adjustSlot.replaceChildren(built.panel.root);
        mixSlot.replaceChildren(built.mix.root);
        lcSlot.replaceChildren(built.light.root);
        hdrSlot.replaceChildren(built.hdr.root);
      },
    });
    d.markPanelReady(op);
    await tick();
    d.markCanvasDrawn(op, { photoId: identity.sourceId, activation: identity.activation, requestId: String(300 + i) });
    d.finish(op, 'ok');
    const r = d.snapshot().records.find((x) => x.opId === op);
    const s = window.__V405__;
    const sliders = built.light.root.querySelectorAll('input[type=range]').length;
    result.samples.push({
      phase: 'expand-light-color', index: i, status: r.status,
      panelReadyMs: round2(r.panelReadyMs), canvasDrawnMs: round2(r.canvasDrawnMs),
      lightSliders: sliders,
      windowListeners: s.listeners.window, totalListeners: s.listeners.total,
      domNodes: document.getElementsByTagName('*').length, inflight: s.inflight,
    });
    if (i === 0 || i === 5 || i === 11) snap('light-color-' + i);
  }
}

try {
  snap('start');
  await roundTrip();
  await continuousSwitch();
  await expandLightColor();
  await tick();
  snap('idle');
  result.listenersByType = { ...window.__V405__.listeners.types };
  result.counts = d.snapshot().counts;
  result.boundaries = d.snapshot().boundaries;
} catch (err) {
  result.errors.push(String(err && err.stack || err));
}
window.__V405_RESULT__ = result;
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
                urlSchemeTask.didFailWithError(NSError(domain: "v405", code: 404))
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
config.setURLSchemeHandler(LocalSchemeHandler(root: frontendDir, probePage: page), forURLScheme: "v405")
let webview = WKWebView(frame: CGRect(x: 0, y: 0, width: 800, height: 600), configuration: config)

var finished = false
let delegate = Delegate { finished = true }
webview.navigationDelegate = delegate
webview.load(URLRequest(url: URL(string: "v405://frontend/__probe__.html")!))

let deadline = Date().addingTimeInterval(30)
var output: String? = nil
var pendingEval = false
while Date() < deadline {
    if finished && !pendingEval {
        pendingEval = true
        webview.evaluateJavaScript("window.__V405_RESULT__ ? JSON.stringify(window.__V405_RESULT__) : null") { value, error in
            if error == nil { output = value as? String }
            pendingEval = false
        }
    }
    if output != nil { break }
    RunLoop.main.run(until: Date().addingTimeInterval(0.05))
}
if output == nil {
    var debug: String? = nil
    var done = false
    webview.evaluateJavaScript("JSON.stringify({has: typeof window.__V405_RESULT__, boot: !!window.__V405__, progress: window.__V405_PROGRESS__, samples: window.__V405_DBG_SAMPLES__ || null})") { v, e in
        debug = (v as? String) ?? "evalerr: \(String(describing: e))"
        done = true
    }
    let until = Date().addingTimeInterval(2)
    while !done && Date() < until { RunLoop.main.run(until: Date().addingTimeInterval(0.05)) }
    fputs("debug: \(debug ?? "nil")\n", stderr)
}
guard let json = output else {
    fputs("timeout waiting for WKWebView workspace probe\n", stderr)
    exit(1)
}
try? json.write(to: outputPath, atomically: true, encoding: .utf8)
print(String(json.prefix(400)))
let ok = json.contains("\"enabled\":true") && json.contains("\"errors\":[]")
exit(ok ? 0 : 1)

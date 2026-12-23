// V4-01 · 独立 WKWebView 宿主：用本轮正式输出的官方 Tauri SDK 验证 IPC 往返与事件退订。
//
// 用法：
//   swiftc scripts/probes/wkwebview_ipc_probe.swift -o /tmp/wkwebview_ipc_probe
//   /tmp/wkwebview_ipc_probe <本轮正式 frontend 目录绝对路径>
//
// 宿主以自定义 v401:// 协议提供本地正式目录（避免 file:// 的 ES module 限制），
// 在页面开始前注入与 Tauri v2 WebView 等价的 __TAURI_INTERNALS__，
// 页面从 ./vendor/@tauri-apps/api/{core,event}.js 导入 invoke/listen，
// 结果以 JSON 打印到标准输出；失败或超时返回非零。

import Foundation
import WebKit

let args = CommandLine.arguments
guard args.count == 2 else {
    fputs("usage: wkwebview_ipc_probe <frontend-dir>\n", stderr)
    exit(2)
}
let frontendDir = URL(fileURLWithPath: args[1], isDirectory: true)
guard FileManager.default.fileExists(atPath: frontendDir.appendingPathComponent("vendor/@tauri-apps/api/core.js").path) else {
    fputs("缺少官方 SDK 输出：\(frontendDir.path)\n", stderr)
    exit(2)
}

let mock = """
(function () {
  window.__V401_CONSOLE__ = [];
  const origError = console.error;
  console.error = function (...a) { window.__V401_CONSOLE__.push(a.map(String).join(' ')); origError.apply(console, a); };
  const listeners = new Map();
  let nextId = 1;
  const ipc = {
    transformCallback: (fn) => fn,
    async invoke(cmd, args = {}) {
      if (cmd === 'plugin:event|listen') {
        const id = nextId++;
        listeners.set(id, { event: args.event, handler: args.handler });
        return id;
      }
      if (cmd === 'plugin:event|unlisten') {
        listeners.delete(args.eventId);
        return null;
      }
      if (cmd === 'plugin:event|emit') {
        for (const item of listeners.values()) {
          if (item.event === args.event) item.handler({ event: args.event, payload: args.payload });
        }
        return null;
      }
      return { cmd, args };
    },
  };
  window.__TAURI_INTERNALS__ = ipc;
  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = {
    unregisterListener(_event, id) { listeners.delete(id); },
  };
})();
"""

let page = """
<!doctype html><meta charset="utf-8"><title>v4-01 ipc probe</title>
<script type="module">
import { invoke } from './vendor/@tauri-apps/api/core.js';
import { listen } from './vendor/@tauri-apps/api/event.js';
const result = { invoke: null, listen: null, unlisten: null, errors: [] };
try {
  result.invoke = await invoke('probe_roundtrip', { value: 42 });
  let received = null;
  const unlisten = await listen('probe-event', (payload) => { received = payload; });
  await invoke('plugin:event|emit', { event: 'probe-event', payload: { ok: true } });
  result.listen = received;
  await unlisten();
  await invoke('plugin:event|emit', { event: 'probe-event', payload: { ok: false } });
  result.unlisten = received;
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
            let file = root.appendingPathComponent(rel)
            guard let read = try? Data(contentsOf: file) else {
                urlSchemeTask.didFailWithError(NSError(domain: "v401", code: 404, userInfo: [NSLocalizedDescriptionKey: "missing \(rel)"]))
                return
            }
            data = read
            if rel.hasSuffix(".js") || rel.hasSuffix(".mjs") { mime = "text/javascript; charset=utf-8" }
            else if rel.hasSuffix(".css") { mime = "text/css; charset=utf-8" }
            else if rel.hasSuffix(".json") { mime = "application/json; charset=utf-8" }
            else if rel.hasSuffix(".html") { mime = "text/html; charset=utf-8" }
            else { mime = "application/octet-stream" }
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
var evaluated = false
while Date() < deadline {
    if finished && !evaluated {
        evaluated = true
        webview.evaluateJavaScript("window.__V401_RESULT__ ? JSON.stringify(window.__V401_RESULT__) : JSON.stringify({boot:false, console: window.__V401_CONSOLE__})") { value, error in
            if error == nil { output = value as? String }
        }
    }
    if output != nil { break }
    RunLoop.main.run(until: Date().addingTimeInterval(0.05))
}
guard let json = output else {
    fputs("timeout waiting for WKWebView IPC probe\n", stderr)
    exit(1)
}
print(json)
let ok = json.contains("\"cmd\":\"probe_roundtrip\"")
    && json.contains("\"ok\":true")
    && json.contains("\"errors\":[]")
exit(ok ? 0 : 1)

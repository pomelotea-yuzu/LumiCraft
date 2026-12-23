# V4-01 · 交接

## 交付与入口

- 统一前端构建：`apps/desktop/scripts/build-frontend.mjs`（`npm run build:frontend -- --out <目录> [--mode dev|release]`），锁定 `typescript@6.0.3`、`@tauri-apps/api@2.13.0`、`@tauri-apps/cli@2.13.0`。`tsconfig.json` 为 `strict` / `allowJs` / `noEmitOnError`，存量 JS 暂不启用 `checkJs`；编译输出在忽略的 `apps/desktop/build/`，不写 `src/`。
- 消费者：`npm run dev` 先 `prepare:dev` 再 `tauri dev --no-dev-server --config build/dev/tauri.dev.json`；`build:release` 显式 `frontendDist`；`build:candidate` 从洁净提交复用同一构建入口；`./scripts/check.sh` 全量先准备 `build/check` 并导出绝对路径 `TAURI_CONFIG.build.frontendDist`，`--rust` 为不依赖前端的单项入口，`--node-tests` 与全量共用自动发现。
- 测试发现：`apps/desktop/tests/<功能域>/*.test.js` → 构建输出 `tests/` 以相对路径引用本轮正式 ESM；`check.sh` 递归发现 `*.test.js`，零发现/缺依赖均返回失败；CI 安装 Node 22 与锁定依赖后调用同一检查。
- 正式源码归位：`src/` 根留 `production.html/css/js`，模块按 `shared`/`culling`/`develop`/`layout`/`export`/`shell` 分组；旧原型在 `prototype/`，七个未接入正式入口的备用模块与其测试在 `isolated/`（`isolated/README.md` 逐项记录正式对应路径），崩溃子进程在 `crates/lumicraft-service/tests/support/`。
- 最终候选：`artifacts/v4-01-verification/builds/20261223-120737-e19be51/LumiCraft_0.1.0_aarch64.dmg`（提交 `e19be51`，arm64，签名验证通过，135 项嵌入前端资产逐项核对 SHA）。

## 关键口径与坑

- `src-tauri/build.rs` 缺模型分支合并既有 `TAURI_CONFIG`，只改 `bundle.resources`，保留传入的 `frontendDist`。
- 候选共用 Cargo target 时，按 target 绝对路径哈希在临时目录建串行锁并写 PID；过期锁以重命名移开，不依赖删除权限。Tauri 内置 create-dmg 在较新 macOS 解析 `hdiutil info` 失败，候选脚本改为 Tauri 构建并签名 `.app` 后，用显式 `-fs HFS+ -fsargs "-c c=64,a=16,e=16"` 生成 UDRW 中间映像再转 UDZO。
- `src-tauri/tests/embedded_assets.rs` 通过 `tauri::generate_context!().assets().get()` 枚举解压后的嵌入资产，逐项核对 `manifest.json` 路径与 SHA；但同一 crate 内 `generate_context!()` 不可调用两次（`_EMBED_INFO_PLIST` 符号重复），所以放在独立集成测试目标。
- 右栏生命周期：`shell/panel_lifecycle.js` 的 `createPanelScope`/`createPanelRebuild` 负责候选代次与整体接纳；`shared/panel.js`、`develop/color_mix_panel.js`、`develop/hdr_controls.js` 与 `bindSlider` 均返回 `dispose()`，由当前实例逆序释放。局部与蒙版滑块为一次性复用控件。`setBlank(true)` 走同一清理路径。
- 切换测量：`shared/switch_metrics.js` 仅在 `?diagnostics=1`、`window.__LUMICRAFT_DIAGNOSTICS__` 或 `prod_boot_hint().diagnostics`（`LUMICRAFT_DIAGNOSTICS=1`）时写入有界记录，经 `report_samples` 落到本机 `js-samples.jsonl`。面板端点=目标视图接纳且关键控件可操作；画面端点=正确照片/激活/请求对应的 Canvas `putImageData` 完成；原生呈现与物理上屏记 `unmeasured`。
- 隔离自动化：`autotest.sh` 不使用 `pkill -f`，每次独立 out-dir/token/完成凭据/日志，只清理本次启动的 PID 与采样器。Tauri setup 在档库裁决与创建日志前核对 `LUMICRAFT_TEST_DATA_ROOT` 是否包含实际 `app_data_dir`，不符即 `exit(78)`。隔离 HOME 已实测使 `app_data_dir` 落在测试专用根下，无需专用 macOS 账户。

## 验证与边界

- 全量 `./scripts/check.sh` 绿（具体数值见最终执行记录）；105 份前端测试自动发现，隔离区 44 项单独复跑通过。原漏列 10 份 45 项用例逐项对应执行。
- 自动化故障路径：正常完成 0、提前退出 1、超时 124（仅清理本次子进程）、数据根错误 78（不创建档库/日志），另一实例始终存活。
- 独立 WKWebView 核对官方 SDK `invoke`/`listen`/退订与 6 类切换样本（同图重绘、无绘制、换片且拒收旧帧、失败、超时、被取代），结果在 `artifacts/v4-01-verification/{ipc-probe.json,wkwebview-switch-samples.json}`；右栏 100 次重建监听数保持常量。
- 最终候选隔离实机：首次开图 `op-1` 配对 `panelReadyMs=13`、`canvasDrawnMs=418`；90 次 AX 切换命中、63 条诊断全 ok 且均配对两端点（面板中位数 6 ms、画面中位数 18 ms），正常关窗退出 0。详见 `artifacts/v4-01-verification/isolated-run.json`。
- 未覆盖/挂账：选片/修图/排版工作区切换按钮已点击但未接入诊断端点；安装版无 JS 检查通道，窗口监听、在途请求与内存 RSS 记未测（DOM 以 AX 元素总数代理 139→229）；原生呈现与物理上屏记未测；本机未做系统级断网开关（候选无外部服务调用）。两张独立 JPEG 漏标复现见 `artifacts/v4-01-verification/mark-repro.md`，留 V4-04 修复并补正常断言；七个隔离模块的正式接入随对应业务 Change；24 个未间接覆盖的正式模块作覆盖线索。

## 提交分组（4 个内聚能力块）

1. `feat(v4-01): 统一桌面构建、归位模块与测试入口` — 构建入口、锁定依赖、目录归位、测试自动发现、Rust 测试整理、TS 试点、隔离自动化与资产核对入口。
2. `feat(v4-01): 右栏实例清理与切换测量端点` — 右栏候选生命周期、控件 `dispose`、两个独立端点与显式诊断落盘。
3. `test(v4-01): 候选交付、隔离自动化与 WKWebView 探针` — 候选串行锁、DMG HFS+→UDZO 打包、官方 SDK 与切换测量探针。
4. `docs(v4-01): 合入规范并归档交接` — 规范合入、索引与归档交接。

# apps/desktop · LumiCraft 桌面端

macOS 桌面应用（Rust + Tauri v2 + 原生 ESM 前端）。正式窗口为 `production.html`，开发、无 bundle Release、候选 DMG 与全量检查都使用同一份锁定依赖和同一个前端构建入口。

## 从新检出启动

```bash
cd apps/desktop
npm ci                        # 按 package-lock.json 准备 @tauri-apps/api、CLI 与 typescript@6.0.3
npm run dev                   # 先构建正式前端到 build/dev，再以 tauri dev --no-dev-server 启动
```

`npm run dev` 每次重跑都会重新编译 `src/` 中的 JS/TS、核对资源引用并生成 `build/dev/frontend/`，然后把该绝对路径作为 `frontendDist` 交给 Tauri，从应用资源协议加载正式窗口。无需手工向 `src/` 拷贝 Tauri 接口文件；`src/vendor/` 不再作为输入或输出。

其余入口：

```bash
npm run build:release         # 构建正式前端到 build/release，再 tauri build --no-bundle
npm run build:candidate       # 从洁净提交构建 macOS 候选 DMG（需本机 CoreML 模型与图标母版）
./scripts/check.sh            # 仓库根全量门禁：准备 build/check、TAURI_CONFIG 覆写、Rust 与前端测试
./scripts/check.sh --rust     # 仅需 Rust 检查时跳过前端准备
```

`build/` 与 `target/` 均为忽略的构建输出目录。开发、检查、Release 与候选各用独立输出目录，构建先在暂存区完成，失败不影响已有产物。候选共用 `CARGO_TARGET_DIR` 时对清理、打包和复制 DMG 串行加锁；遇到占用可稍后重试，或设置 `LUMICRAFT_CANDIDATE_TARGET_DIR` 指向独立 target。

## 前端构建与调试

- `npm run build:frontend -- --out <目录> [--mode dev|release]`：以 `tsconfig.json`（`strict`、`allowJs`、`noEmitOnError`，存量 JS 不启用 `checkJs`）检查并编译；复用 TypeScript 编译器模块解析生成可达模块图，核对 HTML/CSS 引用与运行时登记资源，生成 `<目录>/manifest.json` 输入/输出清单与摘要，并把官方 `@tauri-apps/api` 的 `core`、`event`、传递依赖与许可声明放到 `frontend/vendor/@tauri-apps/api/`。
- `<目录>/frontend/` 只含正式页面、样式、编译后模块与官方 SDK，无测试、源码映射、演示或旧原型；`<目录>/tests/` 并列放置测试树，测试通过相对路径引用本轮正式 ESM，页面结构测试读取本轮正式 HTML。`<目录>/package.json` 声明 Node ESM，位于正式产物目录之外。
- 启动即空白态，用「打开照片…」选图；不带旧原型页跳转。开发取证开关：`LUMICRAFT_AUTOOPEN=<原片绝对路径>` 启动时自动开图（走与面板相同的 `prod_open`）；`LUMICRAFT_DEV=1` 显示 C02 原型跳转与诊断按钮，默认隐藏。

## 结构

```
src/                正式前端源码（页面入口留在根目录，模块按功能归类）
  production.html   正式窗口入口
  production.js     正式窗口模块入口
  shared/           多入口共用的基础模块
  culling/          选片、照片带与比较
  develop/          修图面板、工具与蒙版
  layout/           排版工作区
  export/           出片与预设
  shell/            应用外壳、备份、分享与任务
tests/              按行为与功能域组织的独立前端测试（不进入正式包）
isolated/           未接入正式入口的备用实现与其测试（见 isolated/README.md）
prototype/          旧验证原型，已移出默认构建；复跑前先执行 npm run prepare:dev
src-tauri/          Rust：lib.rs（命令与装配）、production.rs、production/、build.rs、tauri.conf.json
  build.rs          仅当 CoreML 模型缺失时合并 TAURI_CONFIG 的 bundle.resources，保留前端覆写
scripts/            build-frontend.mjs、write-tauri-config.mjs、build-candidate.sh、rawdev.swift、make-icon.mjs
src-tauri/native/   glyphs.swift（Core Text 原生辅助）
```

## 数据与产物（均不入库）

- 真实照片放 `datasets/proto-photos/`（JPG/PNG，自动登记为 `real-*`，EXIF 方向在登记时应用）。
- 经许可的 RAW 样片放 `datasets/raw-samples/`；需要 RAW 验证桥时运行 `npm run rawdev`。
- 自生成夹具与全部导出、trace、采样日志写 `artifacts/`；候选包与构建身份写 `artifacts/v4-01-verification/` 或 `artifacts/v3-27-verification/builds/`。

## 帧与调度约定

- 帧格式：紧凑 sRGB RGBA8（Alpha=255），`tauri::ipc::Response` 携带 4 字节 LE 元数据长度 + JSON 元数据 + 像素；前端固定 `Uint8ClampedArray → ImageData → putImageData`。
- 调度：每窗口最多一个在途 + 一个可替换待处理预览；帧标记照片/代次/修订/序号。
- 导出并发基线串行（`EXPORT_CONCURRENCY = 1`），支持注入单项失败。

见[工程问题与需求](../../docs/engineering/v4-issues-and-requirements.md)与[V4-01 设计](../../openspec/changes/2026-12-23-unify-desktop-build-and-tests/design.md)。

# C14 · 本地人物选择与确认分析闭环 · 交接

日期：2026-12-09。状态：**T01–T17 全部完成并归档**。C14-01～05 有定向自动化、核心像素测试与同包真 GUI 证据；全量门禁 `all gates: ok`。本 Change 不替代 C24 正式安装包放行，也不改判 Q-011 等未测状态。

## 交付内容

- 首版只支持单人照：Apple Vision `VNGeneratePersonInstanceMaskRequest` revision 1 离线生成唯一候选；未检出、多实例、无效蒙版与系统不支持分别提示，不默认挑人。
- 确认人物蒙版是有版本的编辑数据：档库 v5 对象与方案新修订同事务提交，冷重开不重新检测；可修边、替换、停用／移除、撤销／重做；坏对象 fail closed 但仍能进入原方案恢复。
- 人物区与本机 LUT 在适窗、100%、并排比较、兼容单张与正式批项中走同一成像配方；同票冻结，在办与终态重试只按原票复取／核验，不读取当前方案头。
- 分析按真实显影前缀复用；切图、方案、代次与迟到回执不得串用；预算先行并在最后持有者退出后归还。
- 正式打包使用获准分发的 1024×1024 图标母版，候选包内 512／1024 两档均由同一母版派生；Finder 预览显示新版图标。

## 证据

- 构建与身份：`artifacts/c14-verification/build-identity.json`（commit `366f599`，DMG SHA-256 `b02c2360…`，图标母版 `b1385d84…`）。Tauri 自带 `hdiutil create` 在当前沙箱被拒，改用 `diskutil image create from` 从同一 `.app` 生成 DMG。
- 定向测试：`crates/lumicraft-service/tests/c14_person_selection.rs` 10 passed / 1 ignored；`crates/lumicraft-core/tests/c14_person_pixels.rs` 2 passed；覆盖 C14-01～04 的合成反例、事务、失效、预算、编辑回退、像素顺序与双冻结。
- 真人准入：`artifacts/c14-verification/sample-registry.md`；Vision 探针通过，provider `vision.instance.rev1/os/Version 27.2.1 (Build 26B131).revision1`。
- 真 GUI：`artifacts/c14-verification/t15/gui.json` **33/33**；同包 `.app` 在隔离 HOME 断网完成检测、确认、修边／停用／恢复、重开、导入并应用 LUT、人物与 LUT 同档修订 4、当前图出片独立读回 `(2075,3112)`；`finder-dock.png` 记录 Finder 预览。
- 门禁：`./scripts/check.sh` 全绿（JS 109/109）。实施判据摘要见 `implementation/00-summary.md`。

## 支持边界

- 仅承诺单人普通照片的真实 Vision 实例分割、本机 LUT、单人照片主路径和上述同包内测包；多人选人、遮挡分离、皮肤／五官／人体部位、天空、深度、生成式重绘与正式发布均不在本 Change。
- 最低系统版本未下沉： macOS 14+ 才有自动人物能力；更低系统保留启动兼容与手工局部，未作为自动选区支持证据。
- C31 承接真实增量／区域执行轨迹，C32 承接并发验收；Q-011 CR3 另立 Change；C24 才做首版同包放行。

## 接手点

- 增量规范已并入 [analysis-results](../../specs/analysis-results/spec.md)、[local-adjustments](../../specs/local-adjustments/spec.md)、[export-workflow](../../specs/export-workflow/spec.md) 与 [desktop-editor-shell](../../specs/desktop-editor-shell/spec.md)。
- 候选构建脚本现在自带最小 Tauri core/event 入口，避免在受限环境读取 `node_modules`；iconset 1024 档实际文件名是 `icon_512x512@2x.png`。
- 调查 GUI「应用 LUT」错配时得到的关键事实：`onApply` 必须发送当前试用 intent，不能调用 `ticket()` 生成新 intent；已修复，不要回退。

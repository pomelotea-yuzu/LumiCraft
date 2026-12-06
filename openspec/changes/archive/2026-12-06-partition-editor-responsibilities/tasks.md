# FIX04 · 实施任务

本轮仅修订提案。以下任务在独立审阅闭环且用户确认唯一行为例外后执行；`D#` 见[设计](design.md)，场景见[增量规范](specs/desktop-editor-shell/spec.md)。

- [x] **T01｜冻结可复核基线。** 记下 `3bc4344` 或经确认的等价起点、基线日志、生产 IPC 注册与 wire/事件签名、七块测试全名及 ignored 子集；确认正式桌面构建、合成照片、隔离数据根与可执行的 GUI 取证入口。记录[已知回执反例](baseline.md)，不把基线门禁当作该反例通过。D6 · FIX04-01～05。
- [x] **T02｜窄修回执，先不拆文件。** 将受控 promise 反例固化为默认可跑测试，留下旧版失败及只修回执归属后的通过证据；覆盖无令牌取消、切换激活、两请求交错和有效回执正常安装。把这一行为差异与后续搬迁分开 review，禁止夹带 Apply／保存或后台协议改动。D2 · FIX04-05。
- [x] **T03｜搬页面控制器。** 按 D1 提取风格和导出控制器，复跑 T02；把新的受控测试列入 `scripts/check.sh`。运行 `node --test` 原 `style_browser`／`c10_ui`／`export_ui`／`workspace_ui` 测试及新控制器测试：监听只注册一次、选址迟到不提交、C11 正常请求与事件刷新、切图不清批次。D1/D2 · FIX04-01/05。
- [x] **T04｜搬 Tauri 命令。** 按 D3 五组移动，逐项比对 `generate_handler!` 与 wire／事件，跑 `cargo check -p lumicraft-desktop-proto --all-targets` 及该包测试。源码对照与 Rust 编译分别留证，不以宏编译成功代签 wire。D3 · FIX04-02。
- [x] **T05｜搬服务编排。** 复跑 `cargo test -p lumicraft-service --test c09_workspace --test edit_session --test viewport --test pressure_interleave --test exit_export_injection --test frame_accounting --test br02_external_inputs --test ui02_style_browser` 及 `cargo test -p lumicraft-service --lib br03_02`。分开记录旧视口拒绝取票、已在途的替换会话帧丢弃、分析迟到失效，与帧/IPC 租约归还，不互相代签。在现有替换会话用例旁补正向旧帧：先实际执行并持有 A 的 `Ok(frame)`，再激活 B 并交回 A，断言旧帧不被接纳、B 仍可出帧；旧 `Err` 不代签这条。D4 · FIX04-03。
- [x] **T06｜移动内联测试。** 仅按 D5 移七块，按原测试 target 使用 `--list` 与 `--ignored --list` 比对原全名和 ignored 子集；新增用例单列。不将既有 ignored 改成通过或移除。D5 · FIX04-04。
- [x] **T07｜统一验证、交付和归档。** 在 macOS 实跑桌面 target、Node、`./scripts/check.sh` 和[判据](specs/desktop-editor-shell/spec.md)点名的实际 Release 冒烟；按 D6 用 `tauri/custom-protocol` 构建、合成输入和隔离数据根，确认编入新 ESM 后再验。复跑 `shared_targets` 与 `fix03_export_exec`，只复用有效证据。`implementation/verification.md` 记五条场景实际结果、基线／构建身份与证据路径；缺权限或环境标受阻，不请用户代测。必验全部通过，才严格验证增量、合并到主规范并归档更新索引；不改判历史 GUI／RAW／候选包和 FIX03 在办重试的未定点覆盖。依赖 T01～T06。

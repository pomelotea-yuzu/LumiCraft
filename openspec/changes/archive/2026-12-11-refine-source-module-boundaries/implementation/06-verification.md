# T06 · 统一验证与归档

## 构建身份

- 源码基线：`eb9e902` / 当前 HEAD `5879f6d`；工具链 rustc/cargo 1.99.1、node v22.23.4、macOS。
- 基线 Release：`artifacts/refactor-verification/bin/baseline/lumicraft-desktop-proto`，sha256 `5dcf9d893f8d2123f6b5ae560ccc5acedde15b3dfe5488575cc59d2334cfd172`。
- 最终 Release：`artifacts/refactor-verification/bin/desktop/lumicraft-desktop-proto`，sha256 `d90280f832558086e884055491a26d5e7e6f5fde7306f1a3f8f2728ffae51974`，构建日志 `artifacts/refactor-verification/build-final.log`。
- 两次均用 `npm --prefix apps/desktop run build:release`（`tauri build --no-bundle`）。证据只放 `artifacts/refactor-verification/`，历史 UI03 证据未原地改动。

## 判据汇总

| 判据 | 结果 | 证据 |
| --- | --- | --- |
| SC-01 | pass | 最终二进制真 GUI 16/16（`gui/desktop-gui.log`、`gui/desktop/run/gui.json`）；离页/旧帧/旧批受控覆盖见 `02-desktop.md` |
| SC-02 | pass | 服务 8 个定向 target 共 42/42（`service-t03.log`）；不同额度帧租约、失配回滚与冷开均由既有夹具覆盖 |
| SC-03 | pass | 最终门禁全绿；跨 Release 两张成片独立解码尺寸、alpha、逐通道零差且字节哈希一致（`gui/release-readback.json`） |
| SC-04 | pass | 144 个发现文件一对一（唯一改名见 `05-tests-tools.md`）；探针与示例复跑齐备；`./scripts/check.sh` 最终全绿 |

## 门禁与已观察波动

- 最终 `./scripts/check.sh`：`hygiene: ok`、`fmt: ok`、`cargo clippy ... -D warnings` 无告警、`cargo test --workspace` 全绿、Node 171/171、`all gates: ok`；原始日志 `artifacts/refactor-verification/final-check.log`。
- 首次全门禁在并行执行 `c13_local_lut::compare_sides_keep_their_own_lut_bindings` 出现一次失败；单独 `--exact` 复跑通过，随后完整门禁重跑全绿。本轮没有改动 LUT/比较语义，记为本机并行测试波动，不把首次失败当通过，也不据此放宽判据；若后续复现应按质量台账单独调查。

## 归档边界

- 不 push、不打 tag。此 Change 不新增 V2 功能范围，也不是 C18/C22 的功能前置，不代签 C23/C24。
- 真 GUI 只覆盖 UI03 短分支；可控竞态、系统级目录面板故障与性能门槛仍由责任 Change 承担。

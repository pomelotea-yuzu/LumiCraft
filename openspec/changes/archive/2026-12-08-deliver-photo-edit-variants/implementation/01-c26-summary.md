# C26 实施摘要（2026-12-08）

状态：**T01–T16 全部完成**，C26-01～04 均通过定向自动化与一条正式 macOS Release 真 GUI 串联。全仓门禁通过；原始证据见 [artifacts/c26-verification](../../../../../artifacts/c26-verification/README.md)，交接见 [HANDOFF](../HANDOFF.md)。

## 判据 → 结果 → 证据

| 判据 | 结果 | 证据 |
| --- | --- | --- |
| C26-01 旧库升级／默认方案／原片核验 | `pass` | T01 用 `bbf5c8b` 生产配置 Release（二进制 `750f7a566a665d7783ae208a071f6753bf83abd02d8d113869504fc4ae46e080`）建立旧库与参考；16/16 记录通过。v2 旧档 revision 119→123，目标 `1827×1484`，两份同构建 PNG 同为 `186c38fec2e3e3e7d5aab3ca184fbb7c4307cee84e912b4385b9aa661ea0e2a6`。T15 用 C26 Release 升级同一旧库，v3 备份可读回，旧编辑与 crop／源坐标局部保留，跨构建旧效果同目标 RGB 最大差 0。另有 `c26_variants.rs::c26_01`。 |
| C26-02 方案独立保存、接续与拒绝迟到 | `pass` | `c26_variants.rs::c26_02`：同名拒绝、A/B 修订与文档独立、A→B→A 后旧代次撤销拒绝、切回后当前方案身份可继续出票。T15 真 GUI 另存「方案 B 高光」，B 独立右转与 EV 0.95，重开接回 B；并排续修切回原先非当前 A（`legacy-3`），前后对比仍独立。 |
| C26-03 同步与出片按展示清单冻结 | `pass` | `c26_variants.rs::c26_03`：来源／目标修订冲突逐项报告，陈旧 token 拒绝出票；`c26_02` 覆盖切回方案后出票身份不丢。T15 第二张图按「曝光」同步，revision 31→32、已保存 1／失败 0，所选出片独立读回 `5568×3712`，sha256 `0fa0c1936891bee3a62672008fb461940df0bddf7e4c7b0686829e377189913e`。 |
| C26-04 并排比较与侧别独立 | `pass` | `c26_variants.rs::c26_04`：左右方案映射、旧意图拒绝、比较不写指针。T15 真 GUI 并排 100%，两侧名称与画面不同（115391 像素差异），选右侧续修前指针不变，续修后才切到 A。 |

## 正式构建与启动

- 旧基线：`artifacts/c26-verification/bin/lumicraft-desktop-proto-bbf5c8b`，sha256 `750f7a566a665d7783ae208a071f6753bf83abd02d8d113869504fc4ae46e080`。
- C26 最终 Release：`artifacts/c26-verification/bin/lumicraft-desktop-proto-c26`，sha256 `fd0bf30f2a9caea95392712b46ea7cdb382277ba14fe44abb4a1f1ff1047d47a`。
- 真 GUI 用隔离 `HOME`、`LUMICRAFT_DEV=1` 与 `LUMICRAFT_AUTOWORKSPACE` 从正式页面和原生面板驱动；T15 `gui.json` 33/33，通过界面与独立 SQLite／PNG 读回双向核对。
- 全仓门禁：`./scripts/check.sh`，`all gates: ok`。

## 收口说明

实现期修复三个真问题：方案回执保留组图投影；并排续修的左右映射；方案切换后会话内部身份被空值解释器抹掉，导致 UI 显示 A 而出票判陈旧。三处均有定向断言，最后一处已纳入 `c26_02` 出票断言。未测项不因归档改判；可控故障、竞态、重试和范围矩阵仍只引用 T12–T14。

# 04 · T08 定向自动化

日期：2026-12-07。状态：**T08 完成**。新增两类自动化：真实样片 e2e 与合成夹具 e2e；既有失败回归（JPEG/PNG 探测、RAW 守卫、预算压力）全部复用未改判据。

## 1. 真实样片端到端（`tests/c25_inputs_e2e.rs`，`--ignored`）

样片：本机登记的 IMG_1054.HEIC（Display P3）、星轨2.tif（Sequator 16-bit）、_DSC3505.NEF。

| 测试 | 判据 |
| --- | --- |
| `real_heic_routes_to_heic_and_normalizes` | 按内容分流 HEIC；4032×3024；Display P3 走 `Icc` 转换；规范化值域含扩展值（P3→sRGB 越域由工作图承载） |
| `real_stack_tiff_is_ordinary_not_raw_and_keeps_precision` | **带相机 EXIF（Nikon/Z fc）的普通 RGB TIFF 不路由 RAW**；AssumedSrgb；5600×3728；>50k 个不同线性值（16 位不塌 8 位） |
| `tiff_dark_levels_survive_into_working_image` | 独立解码码值 → `srgb_eotf(code/65535)` 逐像素对照（抽样 >1000，误差 <1e-6） |
| `real_nef_still_routes_to_raw` | CFA 证据维持既有 RAW 分流 |

## 2. 合成夹具端到端（`tests/c25_fixtures_e2e.rs`，`--ignored`）

夹具生成（入库脚本，产物不入库）：

- `fixtures/tools/gen_c25_heic.swift`：sRGB/P3/方向 6 HEIC（P3 用 `CGColor(colorSpace:components:)` 保真写入码值）、截断损坏、avif 品牌；`readback_*.rgba` 为解码后源空间码值保真转储（期望表唯一码值来源）。
- `fixtures/tools/gen_c25_tiff.py`：16 位暗部阶梯（同一 8 位码值、不同 16 位码值的成对样本）、SampleFormat=3 浮点（含 NaN/inf）、多页。
- `fixtures/tools/gen_c25_expected.py` + `fixtures/expected/c25_heic_table.json`：sRGB 用 IEC EOTF、P3 用 c03_color.py 解析式（已对 Little CMS 钉住）；方向 6 角点映射按 EXIF 语义独立推导 `stored(sx,sy) → canonical(H−1−sy, sx)`。
- `fixtures/expected/c25_tiff_table.json`：暗部容差 = 最小参考级差（`srgb_eotf(1/65535)`）的 1/4。

覆盖：sRGB 值表、P3 按声明转换且非重贴标签（与 sRGB 直接解释差 >0.02）、方向 6 恰转一次（48×64 + 角点）、损坏/avif 拒绝分类（Corrupt vs UnsupportedFormat）、后缀不符按内容分流、阶梯工作值逐码值对照（容差 = 级差 1/4）、同 8 位码值的相邻 16 位码值可分辨、浮点/多页 TIFF 明确拒绝（点名原因）。

## 3. 预算与接纳

- `budget.rs::single_item_over_hard_limit_is_distinct_from_temporary_squeeze`：硬超限与暂时挤占两类错误 + 释放后重试成功。
- 既有 c08_budget／matrix_e2e／exit_export_injection／frame_accounting 的拒绝分支按 D4 语义改判 `BudgetOverLimit`（夹具均为"单项 > 总上限"形态）。

## 4. 运行方式

```bash
swift fixtures/tools/gen_c25_heic.swift
python3 fixtures/tools/gen_c25_tiff.py
python3 fixtures/tools/gen_c25_expected.py
cargo test -p lumicraft-io --test c25_inputs_e2e --test c25_fixtures_e2e -- --ignored
```

2026-12-07 本机实测：4 + 7 全部通过；`./scripts/check.sh` 全绿。

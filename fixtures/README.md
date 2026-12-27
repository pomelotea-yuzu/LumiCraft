# fixtures/ · 合成测试图

用于单测与对照实验的合成图，由脚本生成、固定尺寸、无损格式。

计划包含：

- `gray-context.png`：灰阶上下文，用于曝光/对比曲线。
- `color-patches.png`：色块，用于白平衡/饱和度/LUT。
- 肤色渐变 + 孤立斑点：磨皮与祛瑕疵的检测召回。
- 纹理区：质感保留。
- 人像边缘：mask 羽化。

约定：`tools/` 放可复现的生成／校验脚本，`expected/` 放独立期望数据；新生成的图片默认写入 `artifacts/<任务>-fixtures/`，不堆在本目录。只有 CI 确实需要且可公开的自研合成夹具才随代码入库；大于 10 MB 遵循洁净度门禁。真实原片、私有资源及实机截图不放在这里。

## C03 方向／色彩夹具

- `tools/gen_c03_fixtures.py`：生成 O（方向 1–8／缺失／非法）与 C（宽色域 ICC、无声明、
  损坏／冲突／仅 gamma-chrm、16-bit 级差、透明彩边）夹具，并写出**独立期望值表**。
- `tools/verify_c03_fixtures.py`：用独立解码器复验期望表（方向坐标映射、色彩期望值）。
- `tools/c03_color.py`、`tools/c03_profile.py`、`tools/c03_png.py`：色彩数学、ICC 读取、
  chunk 级 PNG 容器。三者只增测试工具，不进入应用运行依赖。
- 期望表写入 `fixtures/expected/`（入库）；图片产物写入 `artifacts/c03-fixtures/`（不入库）。
- 口径与实测偏差见 `openspec/changes/archive/2026-12-02-establish-macos-image-pipeline/implementation/03-fixtures.md`。

## V4-13 自制 LUT 文本夹具

- `tools/gen_v4_13_luts.py`：生成自研 `.cube` 文本到 `artifacts/v4-13-fixtures/`（不入库），覆盖有效 UTF-8（含中文标题/注释）、UTF-8 BOM、CRLF、UTF-16 BOM、二进制容器、未知指令、坏样点、短表、1D 表与非单位域。
- `.cube` 属洁净度禁止入库的素材类型，仓库只保存生成脚本；单测使用内嵌文本。

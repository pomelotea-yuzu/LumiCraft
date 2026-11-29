# datasets/ · 对照实验样本

存放"基准实现 vs 本实现"的对照样本、参数记录和评估结果。

- 原图与导出图体积大，默认不入库（见 `.gitignore`）。
- 需要长期保留的样本登记到 `.git-hygiene-allowlist` 后再 `git add -f`。
- 每组样本附一个 `meta.json`：图源、参数、引擎版本、评估指标（ΔE / SSIM）。
- 不存放用户隐私照片与第三方安装包。

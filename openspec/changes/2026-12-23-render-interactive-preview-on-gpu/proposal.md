# V4-5.5 · 修图预览 GPU 化

承接 V4-05。在正式修图工作区打开任何受支持的照片，叠加多种效果后，仍能看着照片连续调节、缩放和平移。**默认画布稳定显示至少 60 个有效新照片帧每秒。** 这是本 Change 的性能交付条件。

## 为什么现在做

- V4-05 的 Metal 后端只接入部分适窗手势。曲线、LUT、蒙版等组合超出它的表达范围。100% 与自定倍率的手势候选在裁出区域后，由 CPU 执行下游算子。[当前预览求值](../../../crates/lumicraft-service/src/lib.rs#L3531) · [Metal 算子范围](../../../crates/lumicraft-core/src/plan/target.rs#L481)
- RAW 每帧按请求的显影参数出浮点位图，Metal 算完同步等待并复制回工作图。SDR 继续在 CPU 做送显转换，经 Tauri 把 RGBA8 交给网页画布。[RAW 显影](../../../crates/lumicraft-io/src/raw/apple.rs#L423) · [Metal 桥接](../../../crates/lumicraft-service/pointwise_metal_bridge.m#L170) · [送显](../../../crates/lumicraft-service/src/preview_flow.rs#L956)
- V4-05 最后的安装包中，同一 RAW 叠加基础光色后，适窗、100% 和自定倍率的应用内渲染中位数约为 20、23 和 28 ms。当时慢拖每 43 ms 才送入一次变化，尚无持续 60 fps 的上屏证据。对照详见 `artifacts/v4-05-verification/gpu-accel-summary.md`。

## 本次范围

- 一次覆盖正式单张修图主画布。输入覆盖当前受支持的普通图、RAW 和 HDR，取景覆盖适窗、100% 和自定倍率。现有修图效果全部进入算子盘点和叠加验收，包括光色、曲线、LUT、蒙版、修复、形变、降噪与锐化、景深与动态模糊、人物、图层与 HDR。
- 打通显影输出、算子求值、视口取样、色彩转换、直方图与照片呈现。将能减少整条链开销的计算迁到 Metal。按阶段复用输入与中间结果，减少逐帧整图求值、同步回读与像素传输。
- 保留照片、取景与覆盖层的对应关系、100% 实际细节、一次拖动的末值与历史语义。确认帧、重开及导出按同一成像配方核对。适用的 GPU 算子供确认帧与导出复用。

## 怎么判断做成了

在本机 Apple Silicon Mac 上，用默认设置和刷新率至少 60 Hz 的显示环境，从正式安装包逐场景核对照片实际呈现的帧。持续输入条件下逐秒达到目标，画面保留当前有效效果、正确取景与实际细节。首开和松手补清单独记录延迟。任何有效场景复现掉出目标时，保留参数与实际路径，修复后复测。用同一候选包完成全部验收后再归档。

影响[单张修图工作区](specs/photo-editing-workspace/spec.md)和[全局曝光连续预览](specs/interactive-exposure-preview/spec.md)。实现与实验见[设计](design.md)，验收与交付见[任务](tasks.md)。

## MODIFIED Requirements

### Requirement: 单张工作区

系统 SHALL 在 macOS 上允许直接打开一张 C03 支持的原片，无需创建项目，提供适窗和 100% 画布、前后对比、撤销／重做、保存状态及全尺寸 PNG 输出。三只圆盘及十四项基础调整依照 `basic-adjustments`；构图、曲线与颜色混合依照 `composition-and-color-tools`；画笔和渐变局部调整依照 `local-adjustments`；基础修补和全图画质依照 `repair-and-detail`。原片 SHALL 保持只读。

#### Scenario: 同构图前后对比

- **WHEN** 用户在调整基础或深入调色、构图、局部、修补或画质后切换「前」
- **THEN** 画布 SHALL 按 `composition-and-color-tools` 保持已确认构图并确定取景，只显示默认全局处理且不含局部、修补及画质效果的画面；切回「后」恢复当前确认效果，切换 SHALL NOT 写入修订或影响导出

### Requirement: 统一源坐标和成像描述

系统 SHALL 按 `local-adjustments` 将可编辑选区锚定在方向校正后的未裁剪源网格，按 `repair-and-detail` 将修补点锚定在同一网格；将裁框保存在旋转及拉水平后、尚未裁剪的构图网格，使用整数半开区间；无用户旋转时两网格相同。预览和导出 SHALL 复用「源图解释 → 全局调整（含依 `repair-and-detail` 排序的修补与画质）→ 局部调整 → 构图取样与裁剪 → 目标取样和输出」的有序成像描述。

#### Scenario: 部分渐变被裁剪后再扩大构图

- **WHEN** 用户裁去部分渐变区域，保存重开后扩大裁剪
- **THEN** 新露出的区域 SHALL 按原源坐标的渐变计算，原保留区域的权重 SHALL 不因裁剪重定位而变化

#### Scenario: 比较无损成片与 100% 裁片

- **WHEN** 同一确认修订、同一裁后坐标、采样及 sRGB 口径生成 100% 裁片与全尺寸 PNG
- **THEN** 100% SHALL 使用输出像素对物理像素 1:1；独立解码 PNG 后对应 RGBA8 SHALL 逐通道相同，全尺寸输出宽高 SHALL 等于裁剪尺寸

# 广色域 SDR 显示

## ADDED Requirements

### Requirement: 在同一 HDR 编辑上切换 HDR 和 SDR 查看

系统必须（SHALL）支持对同一 HDR 版本切换 HDR 和 SDR 预览。SDR 使用稳定普通亮度并平滑压入高光的转换。HDR 使用实际显示能力，在设备或呈现链受限时显示标注为 SDR 模拟的结果并提供超白范围检查。显示状态仅影响观察条件。

#### Scenario: 将 HDR 查看窗口移到 SDR 屏幕

- **GIVEN** 已在可用 EDR 屏查看某 HDR 版本的放大区域
- **WHEN** 窗口移到仅能 SDR 呈现的屏幕
- **THEN** 用原取景显示标注了限制的 SDR 模拟，拒绝旧屏幕帧。编辑值、撤销历史和成片目标保持原状态
- **AND** 返回可用的 EDR 屏后恢复 HDR 查看。呈现暂时失败也可继续使用 SDR 模拟

#### Scenario: 切换 SDR 检查后回到 HDR

- **WHEN** 用户选择 SDR 检查亮部映射后回到 HDR
- **THEN** 两种预览都使用同一版本和当前取景，SDR 检查显示压入的高光层次，原 HDR 编辑可继续

#### Scenario: 对照使用不同输入解释的两个版本

- **WHEN** 用户从 HDR 画布进入原图、修改前或版本对照
- **THEN** 对照标为 SDR 查看，HDR 一侧按对应的输入解释和修订映射。离开对照后恢复单画布原先所选的查看模式

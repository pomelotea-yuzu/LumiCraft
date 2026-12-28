## ADDED Requirements

### Requirement: 脚本能识别有效参数、错误和版本输出

CLI SHALL 区分省略的 EV 和显式无效的 EV，帮助和机器可读版本返回约定格式及退出码。参数错误 SHALL 先于创建输出目录或运行成像检查被报告。

#### Scenario: 回归命令收到无效曝光

- **WHEN** 显式传入不可解析、非有限或规格外的 EV
- **THEN** 命令返回非零退出码并说明参数错误，不产生回归输出

#### Scenario: 调用帮助和机器可读版本

- **WHEN** 调用 `--help` 或 `version --json`
- **THEN** 命令成功给出对应使用说明或可解析并区分应用与引擎的版本结果

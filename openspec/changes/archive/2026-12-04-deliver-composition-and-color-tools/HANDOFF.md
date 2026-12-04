# C06 交接（归档，2026-12-04）

`2026-12-04-deliver-composition-and-color-tools` 已归档。后续 C07／C09／C10／C11／C12 从本页与
`implementation/verification.md` 接手；判据与未测状态不因归档改判。

## 1. 交付了什么

- 四层坐标 S/B/G/O：整数四分之一转 + 细转、拉水平、裁框约束与有效源四边形，统一由 core 计算，
  桌面只消费构图回执；渐变仍锚在 S。
- 曲线（总通道 + R/G/B，点列 0…4096 刻度）与八色域颜色混合（色相 ±30°、饱和／明度 ±100，
  低色度平滑闸门、相邻色域互补权重），与基础／质感／局部共用一个有序成像计划。
- 快照与 `imaging_id` 携带构图／曲线／混合；零角走 C05 快路，90° 整数重排，细转反投双线性，
  Fit 先取样后面积平均；有旋转的 PNG 一律 RGBA，预算按源足迹与成片行带申请。
- 生产页：构图工具条（比例/旋转/拉水平/角度/重置）、曲线编辑器、颜色混合面板。T12 反馈后
  混色的当前值回显与人工填写合并为**同一个数字输入框**，不另设独立读数。
- 存档 schema 2／engine 0.3.0：v1/v2 版本组合与旧档迁读，非法记录封档不覆盖。

## 2. 证据状态（如实）

- **pass**：T01–T11 自动化；15 条受影响 ignored 专项实跑；C06-01～05 的按钮与数字输入路径；
  一次生产构建主路径（真 RAW 右转、曲线端点 2900、蓝域 49、前后对比、撤销 r4→重做 r5、
  真进程重启回到 r5、导出 3712×5568 RGBA 且 alpha 全 255）。逐项见 `implementation/verification.md`。
- **untested**：裁框拖拽、拉水平两点手势、曲线图直接拖点、混色滑杆拖动——宿主抢前台导致系统级
  指针事件到不了 Release 窗口，没有取证，不冒充通过。
- **untested（沿用 C05）**：B11／B12／L02；io 层 21 条 ignored 因 C06 未改 io crate 未重跑。
- C05 的跨二进制 1-LSB 浮点差仍有效：像素等价判据只在**同一二进制上下文**内自比。

## 3. 接手必读的事实

- 参数 key 发布后不改名；新字段的语义变化走 `engine_version`。改 ±30／±100 或色度闸门等于改观感，
  也要走版本迁移。
- 构图、曲线、混合进 `imaging_id`，但**不进** `develop_key`：改这些下游值不重跑显影／工作图缓存。
  只有换执行目标才改 `plan_id`。
- 渐变在 S；裁框在 G；成片取片在 O。前端不重算旋转，先取构图回执再请求同代取片；
  `compositionId`＋`editGeneration` 不符即拒，旧帧与旧映射按帧门禁丢弃。
- 工具视图看完整 G，源图外区域用棋盘格示意；同快照导出的 PNG 已核实全不透明，棋盘格不进成片。
- 草稿未确认时控件值可能与角标上的已确认版本不一致；点“确认快照”或正常手势收尾后统一。
  工具只改自己所属数据，全部重置是同批补丁，一个修订。

## 4. 环境与命令

- 门禁：`./scripts/check.sh`（fmt／clippy -D warnings／workspace 测试／Node 56 条／洁净度）。
- 构建位置：`target/release/lumicraft-desktop-proto`；重建：`cd apps/desktop && npm run build:release`。
- 启动：直接运行该二进制（首页点“生产服务验证 →”进生产页）；验收可用
  `LUMICRAFT_AUTOOPEN=<原片绝对路径> ./target/release/lumicraft-desktop-proto` 直接打开同一张图。
  GUI 存档根：`~/Library/Application Support/app.lumicraft.prototype/workspace/`。
- 本机 GUI 驱动：`~/Developer/tools/uiauto/axlib.py` + 本 change 的
  `artifacts/c06-verification/tools/t26.swift`（编译到已授权的 `/tmp/t25`）。原 t25 写死旧 bundle id
  `cn.lumicraft.proto`；直启二进制没有 bundle id，改造版按进程名 `lumicraft-desktop-proto` 定位。
  按钮用 AXPress 可靠；系统级鼠标/键盘事件到不了 Release 窗口。

## 5. 版本控制

按授权本地 commit（T10 `3592ee2`、T11 `046c1cd`、单框修复 `62d8be9`、T12 `1419c5f`）；
不 push、不打 tag（双远程同步由用户手动执行）。

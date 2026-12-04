# 02 · 构图几何（T02）

日期：2026-12-04。范围：D1／C06-01 的纯几何部分。不包含取片执行（T06）、桌面回执与视口（T07）、
画布工具交互（T08）；不做透视、翻转与补边。

## 做了什么

`crates/lumicraft-core/src/geometry.rs`，四层坐标一次转换：

| 层 | 定义 | 谁在用 |
| --- | --- | --- |
| S | 方向校正后的未裁源网格 | 渐变端点、质感邻域、`is_inside_source` |
| B | S 顺时针四分之一转后的整数基准网格（只交换宽高） | 转 90°、取样反投的整数段 |
| G | 绕 B 中心细转后、`ceil` 包住旋转边界矩形的未裁网格 | 取景、裁框、拉水平、覆盖层 |
| O | G 内裁框减去左上角 | 100%、适窗、分带输出（T06） |

- **映射**：`source_to_base`／`base_to_source` 是四个整数置换；`base_to_grid`／`grid_to_base`
  是绕中心的旋转与逆；`source_to_grid`／`grid_to_source` 组合两者；另有
  `grid_pixel_center_to_source`、`output_pixel_center_to_source`、`output_to_grid`／
  `grid_to_output`、`output_region_to_grid`。零细转走恒等，保证 G 就是 B（不引入浮点噪声）。
- **判据**：`contains`（G 点是否在有效源四边形内，含边界）、`contains_crop`（四角 + 至少 1×1）、
  `is_inside_source`（反投点是否在 S 内，供取样前判域）。
- **取样范围**：`source_footprint` 反投可见区域四角取 AABB、外扩 1 像素双线性 tap、夹到 S；
  完全在源域外返回 `None`。质感 halo 不在这里加（属于调度侧）。
- **拉水平**：`level_angle(current, from, to)` 把线段方向折到 `(-90°, 90°]` 后抵消当前候选角，
  因此反向画线结果相同；退化线与越出 ±45.0° 的结果返回 `None`。
- **转 90°**：`rotate_crop_clockwise`／`counterclockwise` 是纯整数转框；`rotate_composition`
  加减四分之一转并保留细转。G 的宽高在转 90° 前后严格互换，所以连续四次回到原构图。
- **裁框求解**：`fit_crop`（零细转按边收回；有细转绕中心等比缩小，原中心无解才移到图心；
  最后向内落整数框，比例锁按最简整数比取倍数、在框内居中）、`reframe_crop`（角度变化后
  把起始框中心经 S 映到新 G，保留中心与已有宽高比）。
- **接线**：`EditDocument::validate` 改为调用 `FrameGeometry::new`，新增
  `DocumentError::CropOutsideSource`（`geometry.crop_outside_source`）；归档把它归为
  `IncompatibleReason::Geometry`。T01 里"非零细转只查形状"的缺口就此关闭。

## 证据（判据 → 结果 → 命令）

| 判据 | 结果 | 命令／用例 |
| --- | --- | --- |
| 四分之一转是整数置换、宽高严格交换、零细转恒等 | pass | `cargo test -p lumicraft-core quarter_turns_are_exact_integer_permutations`、`zero_fine_angle_is_an_exact_identity_on_the_base_grid` |
| 细转网格是 ceil 边界框；S 中心映到 G 中心 | pass | `cargo test -p lumicraft-core fine_rotation_grid_is_the_ceiled_bounding_box` |
| 正逆映射在四转数 × 七个角度上互逆（含 ±45.0°） | pass | `cargo test -p lumicraft-core mappings_round_trip_across_quarter_turns_and_angles` |
| 拉水平抵消倾斜、反向一致、退化与超限不提交 | pass | `cargo test -p lumicraft-core level_angle_cancels_tilt_and_ignores_direction` |
| 裁框必须在有效源四边形内（含边界），细转缺框拒绝 | pass | `cargo test -p lumicraft-core crop_must_lie_inside_the_source_quad`、`cargo test -p lumicraft-service crop_outside_the_source_quad_is_refused_as_a_whole` |
| 源足迹外扩一个 tap、贴边截断、域外返回 None | pass | `cargo test -p lumicraft-core source_footprint_expands_one_tap_and_clips_to_the_source` |
| 裁框收回：轴对齐按边、细转绕中心、比例锁落整数 | pass | `cargo test -p lumicraft-core fit_crop_shrinks_inside_the_frame_and_honours_locks`、`fit_crop_keeps_the_centre_when_angled` |
| 角度变化保中心与已有比例；转 90° 四次回原构图 | pass | `cargo test -p lumicraft-core reframe_keeps_the_centre_and_the_existing_ratio`、`rotating_four_times_returns_to_the_same_composition` |
| 门禁 | pass | `./scripts/check.sh`（fmt／clippy -D warnings／全 workspace 测试／Node 37 条／洁净度） |

## 边界与已知缺口（如实）

- **还没有像素证据**：本任务只钉几何。C06-01 的"预览与输出无空角""旋转后取样不含域外颜色"
  要等 T06 把 `output_pixel_center_to_source`／`source_footprint` 接进共享执行后才可判。
- **视口不进来**：适窗、100%、平移、DPR 与 CSS 坐标仍归桌面与目标侧；G／O 只给尺寸与映射。
  T07 的"同代尺寸回执"要把 `FrameGeometry` 的 `grid`／`output`／`quad` 发出去，本任务不定义 IPC 字段。
- **足迹是保守超集**：旋转后的矩形在 S 上是斜的，AABB 必然略大；逐像素是否在域内由
  `is_inside_source` 判（T06）。halo 由调度侧在同一足迹上扩，不在几何里写死 46。
- **比例锁不入档**：`AspectRatio` 只给工具用，文档里没有它；T08 负责在转 90° 时调用
  `swapped()`。
- **拉水平的输入是 G 坐标**：取景层显示 G（裁框外内容可见），调用方先把画布点落到 G；
  若在裁切成片上拉线，结果会差一个裁框平移。T08 必须按构图工具视图传参。
- **`fit_crop` 的轴对齐分支是"砍越界边"**：整框被拖到完全离开 G 时返回 `None`（无解），
  不做自动回中；自动回中只用于细转绕中心缩小失败的情形，与设计一致。

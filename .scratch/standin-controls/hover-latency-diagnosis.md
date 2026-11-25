# 替身 hover 延迟与 idle band 遮挡强度：诊断

> 范围：第三轮真机验证的两个现象。hover 延迟已定位并修复；band 强度给数值建议，不改默认视觉规格（由 owner 拍板）。
> 日期：2026-11-25

## 1. Hover cluster 有时 1s+ 才淡入

### 1.1 链路（file:line）

1. 指针事件：`crates/spool-platform/src/system_event_sources.rs:120-152` 装 global/local
   `MouseMoved` monitor；`dispatch_pointer_event` 在 `:228-255` 转成 `PointerEvent::MouseMoved`。
2. 进引擎 loop：`crates/spool-daemon/src/engine_loop.rs:166-183` 每个 tick 用 `try_recv`
   取一批输入；`:35-61` 只合并**连续**的 move/drag；`:63-72` 同一批里先处理 pointer、
   最后一个 `LoopBoundary` 交给 `on_tick`。因此 hover 与 tick 在同一迭代，不存在额外节拍。
3. 引擎：`crates/spool-daemon/src/engine_host/interaction.rs:45-59`，`MouseMoved` →
   `update_standin_control_hover`（`:53-56`）。
4. Hover 判定：`crates/spool-daemon/src/engine_host/standin_controls.rs:227-289`。
   `:253-269` 设置 `controls.hovered` 并调用 `present_standin_controls`；能力未知时
   `:266-268` 只 mark `DirtyReason::StandinCapabilityPending`。
5. 显形闸门：`standin_controls.rs:722-741`。`visible && !knows_capabilities` 时
   `set_controls_visible(window, false)` 并直接返回——**能力没落地前，簇一律不显示**。
6. 能力读取原本只发生在 reconcile：`crates/spool-daemon/src/engine_host.rs:2660`
   （在 `sync_visible_spaces_with_snapshot` 内），每趟最多 2 个
   （`standin_controls.rs:54`, `:874-884`）。
7. Reconcile 被 AX 快照 generation 闸住：`crates/spool-daemon/src/engine_host/reconcile.rs:175`
   `prepare_window_snapshot()` 返回 false 时整趟 requeue 并 return，能力读取不会发生。
8. 显形到平台淡入：`crates/spool-platform/src/system_standin.rs:582-590` →
   `crates/spool-platform/src/standin_controls.rs:274-288`，`CATransaction` +
   `hover_fade_in_seconds = 0.12s`（`spool-domain/src/presentation.rs:178`）。

### 1.2 可能导致 1s+ 的条件（按可信度）

1. **（根因）hover 的显形被串在“快照 generation 闸门之后的 reconcile”上。**
   快照 generation 在窗口事实/布局写入后失效；`prepare_window_snapshot` 需要 worker
   重新 `cg::enumerate_all` + 对每个 PID 读 AX 事实（`spool-platform/src/window_snapshot.rs:585-634`）。
   一次全量抓取随 app/窗口数量轻易到数百 ms，慢 app 可 >1s。期间 hover 只会保持隐藏。
2. **能力读取预算 2 个/趟，而每趟 reconcile 又要消耗一个新的快照 generation。**
   presenter 里挤着 N 个替身时，未知能力的窗口排在预算外，`deferred_unread` 让下一趟
   再来——每趟都要再全量抓一次。N≥5 时首个 hover 可能等两三趟抓取。
   （`standin_controls.rs:866-889`）
3. **能力读取失败/返回 `Ok(None)` 的窗口永远没有已读记录。**
   `read` 返回 `Ok(None)` 只是遗忘缓存，不会 mark dirty；只有 hover 才推动下一次读取
   （`standin_controls.rs:913-920`）。这类窗口的首次 hover 必然走 1 的最慢路径。
4. 能力已读过的窗口不受影响——这解释了“不是每次”：同一替身第二次 hover 是即时的。
5. 未尽排除、但影响量级较小的项：指针事件合并只保留最后位置（不增加延迟）；
   `stand_in_is_in_pointer_space_quiet` 每次 move 读 display/Space 事实
   （`interaction.rs:255-270`，SkyLight，非 AX）；loop 60Hz 默认（`spool-domain/src/config.rs:179`）。

### 1.3 确定性回路与修复

回归测试：`crates/spool-daemon/src/engine_host/tests.rs`
`hover_reveals_the_cluster_without_waiting_for_a_window_snapshot_generation`。

- 红：`snapshot_pending = true`（reconcile 被闸住）时 hover → `on_tick()` 后
  `set_controls_visible` 仍是 `(WindowId(1), false)`。
- 修复：`reconcile.rs:168-172` 在快照闸门**之前**调用新的
  `refresh_hovered_standin_control_capabilities`（`standin_controls.rs:905-925`）：
  只对当前 hover 的替身做一次单窗口 AX 能力读取（`:927` 的
  `read_standin_control_capabilities`，由原 reconcile 读取体抽出，行为不变）。
  显形落在同一 loop 迭代；指针路径本身仍不读 AX。
- 绿：同一测试在同一次 `on_tick()` 内变为 `(WindowId(1), true)`，且只读 1 次能力。
- `cargo test -p spool-daemon`：384 passed。

修复后 hover 延迟 ≈ 一个 loop tick（≤16ms）+ 单窗口 AX 读取 + 0.12s 淡入，
不再等待全量快照 generation，也不再排在 2 个/趟预算之后。

## 2. Idle band 遮挡强度不足（仅诊断与建议）

### 2.1 当前数值

`StandInControlsPresentationSpec` 默认（`crates/spool-domain/src/presentation.rs:158-179`）：

| token | 当前值 |
| --- | --- |
| `band_width × band_height` | 120 × 44 pt，左上角 |
| `band_corner_radius` | 10 pt |
| `band_veil_alpha` | 0.80 |
| `band_fade_exponent` | 1.2 |
| `band_veil_color` | `#1C1C1E` |
| `band_blur_downscale` | 14（截图像素） |

公式（`crates/spool-platform/src/standin_controls.rs:364-370`）：

```
α(x,y) = 0.80 · (1 − x/120)^1.2 · (1 − y/44)^1.2
```

**关键事实：模糊副本和 veil 共用同一个 ramp。** `ramp_image` 同时用作
`band_mask`（遮住模糊副本）和 veil 的 contents（`standin_controls.rs:74-81`）。
所以原截图漏出的比例是 `(1 − m)(1 − v)`，在灯的位置上 m 与 v **同时**变小。

截图是被拉伸到替身 bounds 的，所以截图里烘死的红绿灯位置 =
窗口内位置 × k，k = 替身尺寸 / 真实窗口尺寸。灯心在窗口坐标约为
(16,16)、(39,16)、(62,16)（research §5.1）。当前有效 α：

| k | close | minimize | fullscreen |
| --- | --- | --- | --- |
| 1.0（替身≈窗口大） | 0.39 | 0.29 | **0.19** |
| 0.9 | 0.43 | 0.33 | 0.24 |
| 0.7 | 0.50 | 0.41 | 0.33 |
| 0.5 | 0.58 | 0.51 | 0.44 |
| 0.3 | 0.66 | 0.62 | 0.57 |

原截图灯像素的最终漏出 = `(1−α)²`：k=1.0 时 close 37%、minimize 50%、
fullscreen **65%**。这就是 idle 时仍能隐约看到灰色灯的原因——灰是因为
`#1C1C1E` veil 把残色去饱和了。

模糊半径：target 像素 ≈ `14 × 替身宽 / 截图宽` pt（retina 2x 且 k=0.5 时约 3.5 pt），
相对灯直径（`14k` pt）约半个灯；模糊只能把灯变成柔斑，**遮挡必须靠 veil**。

### 2.2 建议（owner 拍板，未改默认）

1. **把 ramp 从纯乘积改成“平台 + 衰减”。** 在控制器簇可能覆盖的区域保持满强度，
   再向 band 右/下边缘衰减；band 尺寸与圆角不变：
   ```
   α(x,y) = base · rx(x) · ry(y)
   rx(x) = 1                         x ≤ 78
         = ((120 − x)/(120 − 78))^1.2   x > 78
   ry(y) = 1                         y ≤ 30
         = ((44 − y)/(44 − 30))^1.2     y > 30
   ```
   （78 × 30 pt 覆盖绘制簇 0..69 × 0..23 以及 k≤1 的全部烘死灯位，含余量。）
2. **`band_veil_alpha` 0.80 → 0.85**（research §4.3 实测“必须接近 0.8–0.85”）。
   两项合并后，所有 k 下三个灯位都是 0.85，原截图漏出降到 `(0.15)² ≈ 2%`；
   k=1.0 时从 37–65% 降到 2%。若真机仍见极淡残影，可试 0.88（漏出 ~1.4%）。
3. 可选：若平台+veil 后仍看到彩色柔斑（而非灰斑），把 `band_blur_downscale`
   14 → 28 截图像素（约把擦除半径翻倍）。这属于观感取舍，优先级低于 1 和 2。
4. 不建议只调大 band 尺寸：问题是 ramp 在灯位就衰减了，扩大 band 只会把零点多推
   出去一点，灯位 α 仍低于 0.5。

### 2.3 已实现（2026-11-25）

- `band_veil_alpha` 默认 0.85，`band_fade_exponent` 仍是 1.2。
- 平台期改为**从簇几何推导**而不是写死 78×30：`standin_control_plateau_size` 返回三按钮
  命中包络（默认 `leading_inset + 3*14 + 2*9 + hit_padding = 73` × `9 + 14 + 4 = 27` pt）。
  烘死的三个灯位（x≤69、y≤23 pt）完整落在平台期内，α 恒为 0.85。
- 平台期后用 `BAND_VEIL_PLATEAU_TRANSITION = 0.12`（每轴 band 长度的比例）宽的
  smoothstep 接入 `(1 − progress)^1.2` 指数曲线；smoothstep 两端斜率为 0，所以平台边界
  值与斜率都连续，没有硬边。原建议里的 78×30 余量区仍在过渡带前段：`(78,30)` 处约为
  base 的 0.84（x 单独 0.96、y 单独 0.88）。
- ramp 位图在 band 被替身裁短时按真实 band 尺寸重新生成，平台期在屏幕上始终是
  73×27 pt，不会因拉伸而缩水。

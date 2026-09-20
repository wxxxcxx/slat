# Native tab 展示连续性：实现记录（B 生命周期与展示投影）

日期：2026-09-20。范围：运行代码与 mock/单测实现；真机验收由协调者负责。
对应方案：[native-tab-presentation-plan-2026-09-20.md](native-tab-presentation-plan-2026-09-20.md)。
本文件只记录本轮实际改动、验证结果与已知限制；真机证据不在本轮范围内。

## 实施边界

本轮实现了方案 B（统一表达交接待定期，保持展示投影而暂停操作），并落实方案 A 中
属于展示身份的部分（稳定逻辑身份与原生操作句柄分离）。范围声明：

- 未执行 GUI 操作、未重启 daemon、未运行任何 Spool 变更命令。
- 未新增计时器、防抖窗口、重试续期或备用匹配算法：期限复用既有
  `handover::ADMISSION_GRACE`。
- 未全局放宽 `AvailableWindows`，未伪造 `ObservedWindowFrame`，未变更公共 wire schema。
- 未改动 handover 的配对判定逻辑、`notify.rs`、`events.rs`；配对修正另行分派。
- 既有 dirty 改动全部保留；本文件不修改其他工作者的文件。

## 设计

### 1. 单一生命周期出口

`reconcile::WindowUnavailable` 从「一个布尔失效位 + 确认计时器」改为显式阶段：

```
enum UnavailablePhase {
    Provisional { observed: Duration, bounded: bool },
    Absent { observed: Duration },
}
```

- `observed` 是本 entity **首次**被观察到离开的时刻，任何阶段都保留、从不续期。
- `bounded` 记录首次离开时原生 surface 是否已经消失：只有它给期限。
- `Absent` 保留 `observed`，因此后续到达的销毁决策仍从同一时刻计算，不会开启第二个时钟。

`excludes_from_layout_projection()` 名称与调用形状不变，语义现在严格是「已确认缺席」，
它单独决定**布局槽位与 Bar 图标**的移除。边框**不由它单独决定**：`border_held` 是另一个
条件写入的决策，`bounded: false`（原生 surface 仍在）的 hold 会保留槽位与图标却失去边框，
因此「槽位在 = 边框在」并不成立。暂停操作本身不再把它置真，因此 `bar/state.rs`、
`LayoutParticipants::contains`、`layouts.rs` 的既有过滤无需改动即保持正确。

`bounded` 允许**单向**升级 `false -> true`：首次暂停时 surface 仍在，之后的观察才看到它
消失。升级发生在 `after_suspension_request`，只改 `bounded`，**不改变 `observed`**，
所以期限仍从首次离开起算，不会因为「后来才变确定」而被推后。

### 2. 有界期限，来源唯一

期限 `PRESENTATION_HOLD` 直接复用 `handover::ADMISSION_GRACE`（100 ms，改为
`pub(crate)`）。区分两种到期：

| 决策 | 到期规则 |
| --- | --- |
| 槽位 / 图标（`slot_expires_at`） | 仅 `bounded` 的 hold 到期；有 live surface 证据的 hold 保持原行为 |
| 边框（`border_expires_at`） | **任何** provisional hold 都到期 |

理由：原生句柄仍存在可以解释「暂时保留槽位与图标」，但不能解释「无限期在某个
已不再对应当前原生 surface 的矩形上画边框」。

唯一的延期来源是成对 Space handover，且绑定到**离开窗口自身的 incarnation**
(`holds_departure`)。成功者 ID 的 pending intake (`is_pending`) 被刻意排除：那是 target
绑定的证据，不能代表本 entity 的离开。

### 3. 一个离开，一个时钟

`SurfaceAdmissions::defer_retirement` 新增 `departure: Duration` 参数，由拥有该时钟的调用方
提供（`WindowUnavailable::suspended_at()`）。此前它用 `self.now` 另起一个 100 ms 宽限，
于是同一次离开会有两个互不相干的期限：暂停在 t0 起算，销毁在 t90 才被注意到时又得到
100 ms，实际存活到 t190。现在两条路径共用 t0。

同一原则贯穿到展示决策：`resolve_presentation_holds` 取
`min(recorded_departure, phase.observed)` 作为 epoch。

### 4. 确认帧的保留

`ObservedWindowFrame` 是**当前**观察，会在多条路径中被先行移除（root 追踪确认了
「移除先于 suspend」）。移除它不得抹掉窗口最后所在的位置，否则稍后在同一帧内产生的
suspend 无从得知该把边框留在哪里。

新增 `ConfirmedPresentation(IRect)`：`remove_observed_frame` 在移除观察时保留最后确认矩形；
`suspend_window` 优先取当前观察、回退到它。这是保留而非发布——它不会被当作新的原生
观察读回，也不会重新成为 `ObservedWindowFrame`；`resume_window` 与 `replace_target`
都会清除它。

### 5. 单一决策，消费方只读

`resolve_presentation_holds` 每帧决定两件事并写入组件：是否仍占投影槽位（`phase`）与
是否仍可绘制边框（`border_held`）。Overlay 消费 `retained_presentation()` 的**决定结果**，
不再自行计算时间。

该系统登记在 `Update`，`after(reconcile_windows)` 与 `after(handover::reconcile)`：
它必须在产生 suspend 的审计之后、以及可能延期 hold 的交接判定之后运行，否则同一帧内
做出的决定会立即失效。

### 6. 稳定展示身份与原生绑定分离

- Overlay：`SpaceOverlayTarget` 增加 `focused_entity: Option<Entity>`；`DecorationPresentation`
  以稳定 `identity` 判定焦点变化，`target_id` 仅作为被装饰窗口的原生句柄元数据传递。
  仅替换原生句柄（交接）不产生位移、不启动插值，也不打断正在进行的过渡。
- Overlay 自身 surface 的重排决策提取为纯函数 `requires_reorder(presented_identity, target_identity)`，
  按稳定 Entity 判定，不按 `WinID`：原生句柄不是 overlay 的绑定对象，ID-only 交接不应把
  alpha 降到 0 再重排。
- 变更检测：`overlay_dirty` 增加 `Changed<WindowUnavailable>` 一项。没有它，hold 的**结束**
  既不改变 `ObservedWindowFrame`（移除/添加只报告一次）也不改变 strip，边框会一直画到
  某个无关变化恰好到来。

为避免这一项反过来把 overlay 变成每帧重绘，所有决定写入都做成条件写入（仅在实际翻转时写），
且 `WindowUnavailable` 的确认计时器通过 `bypass_change_detection()` tick——它是内部簿记，
不是展示变化。

## 验证

全部在本工作树、未重启 daemon 的前提下完成：

| 命令 | 结果 |
| --- | --- |
| `cargo fmt` | 干净 |
| `cargo test -p spool` | 1239 passed / 0 failed / 2 ignored |
| `cargo test --workspace` | 全目标通过（1239、24、6、98、4、0、0、0） |
| `cargo clippy -p spool --tests` | 仅 1 条既有 warning（`src/events.rs:36`，属其他工作者 dirty 改动） |

未使用 `--test-threads=1`，未执行 `cargo clean`。

### 回归测试（`src/tests/presentation_hold.rs`，12 项）

两项经反向验证确认真能捕获对应缺陷（移除修复即失败）：

- `an_explicit_retirement_reuses_the_suspension_clock` — 使用明确的 AX 销毁刺激
  （捕获 incarnation → t0 撤出并 reconcile → t+80ms settle → 注入 `WindowDestroyed{Accessibility}`
  → t+96ms 断言仍存在 → t+112ms 断言已移除）。去掉时钟复用修复后恰在 t+112ms 失败。
- `a_running_then_expired_hold_marks_the_component_only_when_it_decides` — 用注册一次的持久系统
  `Query<Ref<WindowUnavailable>>` 逐帧观察变更位（不用 `World.get_ref`，无生产调试代码）。
  它同时断言两段：hold 仍在 100 ms 期限内且未做任何决定时不得标记；期限过后已确定的缺席
  也不得每帧重新标记。去掉阶段写入守卫后第二段失败。

其余十项覆盖：无成对边时撤出仍保留槽位/边框/身份；无交界到期转为确认缺席；后续缺失观察不续期；
live 句柄保留槽位但边框仍有界；无关 edge 不能延期；最小化不构成确认缺席；hold 只绘制
真实确认过的矩形；到期后到达的销毁不复活；真实关闭移除投影；被 hold 的窗口不发出任何原生命令。

Overlay 侧：`an_id_only_rebind_does_not_reorder_the_overlay_surface`、
`rebinding_the_native_handle_keeps_the_border_and_refreshes_its_metadata`、
`rebinding_mid_animation_preserves_the_running_transition`。

## 改动文件

- `src/ecs/reconcile.rs`：阶段模型、有界期限、`ConfirmedPresentation`、
  `resolve_presentation_holds`、条件写入。
- `src/ecs/systems.rs`：overlay 输入增加 `retained_frames`；`resolve_overlay_target` 的
  retained 分支；`resolve_presented_target` 提取；`spool::presentation_diagnostics` 追踪。
- `src/ecs/params.rs`：`Windows::is_parked`（供 retained 分支判定可见性）。
- `src/ecs.rs`：登记 `resolve_presentation_holds` 及顺序；`overlay_dirty` 增加 hold 决策项。
- `src/ecs/triggers.rs`：销毁触发器复用暂停时刻；参数并入既有 `DestroyWindowState`。
- `src/ecs/handover.rs`：`ADMISSION_GRACE` 提为 `pub(crate)`；`defer_retirement` 接受
  departure 时刻；新增 `departure_observed`。
- `src/overlay.rs`：稳定 `identity`、`requires_reorder`、`needs_order` 按身份判定。
- `src/tests.rs`、`src/tests/presentation_hold.rs`：新测试模块。

## 已知限制

- 真机验收（Finder/Ghostty 连续采集、录屏）不在本轮范围，由协调者执行。
- 配对信号本身的漏配/错配（如 Ghostty 观察到 popup 的无关 leave）会导致交接失败并退回
  普通接入路径；这属于配对判定的修正，本轮未改动该路径。
- 期限取值沿用既有 100 ms 边界，未做真机调参。

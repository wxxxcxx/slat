# 布局过渡改由引擎自持时间线：逐帧 AX 写真实窗口（路线 B）

> **Status:** ready-for-agent
> **来源：** Item #152（owner 2026-12-06 拍板：照搬 Rectangle 形态，spool 自己插值、逐帧写真实窗口；观感已用一次性原型确认可接受；自适应调频放到真正实现时做）
> **前置阅读：** ADR-0044 及其 2026-12-03/04/06 四条 Amendment、ADR-0032（状态一致性）、ADR-0038、`docs/reference/wm-animation-techniques.md`（Rectangle / Hammerspoon / yabai 三节与结论）、`GLOSSARY.md`（Layout Effect / Transition Kind / Staged Animated Write / Tween Settle Check）

## 问题陈述

直写路径把插值交给应用：`Animated` 意图下保持 `AXEnhancedUserInterface` 为 true，让 AppKit 自己播 tween。实测（Item #145 探针 + Item #152 原型）暴露四个不可修的结构问题：

1. **时长与缓动不可控**：0.1–0.27s、逐 App 不同，spool 无法统一观感。
2. **`AXEnhancedUserInterface` 关不掉**：本机 5 个 App 读得到、`settable=true`，但写入一律 `-25208 NotImplemented`；现有 `Instant` 路径依赖的「关 EUI」一直静默失败（返回值被丢弃，恢复同样失败却因读回仍是 true 而误判成功）。
3. **一次性大跳 position 写被吞**：`err=0` 但窗口不动、只有 size 生效（`size` 触发的 relayout 覆盖了 position），这正是 #145「位置没动、只有尺寸变」的直接成因。
4. **在飞改目标无从表达**：应用不会重启 tween，第二段只能等第一段走完再瞬跳；而七个主流实现（Hyprland / picom / komorebi / Seelen / SwayFX / Hammerspoon / yabai）的一致语义是「取消时不落位 + 从当前视觉位置续飞」。

## 解决方案

**改为路线 B：spool 自持时间线，逐帧用公开 AX 写真实窗口。** 布局过渡不再把插值交给应用：每趟布局仍然只产出「目标帧 + 过渡意图」，由引擎按自己的时间线逐帧写中间帧，动画结束写目标帧并回读核对。替身路径（快照飞行）保持不变。

已验证的可行性（一次性原型 `/tmp/proto-152-perframe/animator.swift`，独立进程、只借 AX）：

- 单窗 0.2s 动画 24/24 帧全部发出（65fps），每帧 position+size 写入 p50 1.1ms、p90 7.4ms、max 8.6ms，0 次超 16.7ms，起点零迟到；
- 两窗交换（去程 + 回程各 15 帧 × 2 窗口 = 60 次写）帧全部发出，回读精确命中对方矩形（dx/dy/dw/dh 全 0），但同一段代码在不同窗口上 p90 摆动到 19.6ms、max 50ms，60 次写里 10 次超预算、28 次帧起点迟到超 16.7ms ⇒ **代价长尾很宽，必须做跨度感知的节拍与分摊**；
- 在 EUI 未关闭（也关不掉）的情况下，逐帧小步写仍然精确落点、无回弹、无残留 tween。

## 用户故事

1. 作为一个用户，我想让交换、重排、最大化等布局变化用**统一时长与缓动**平滑过渡，以便观感一致、不随 App 变。
2. 作为一个用户，我想让动画期间连按两次交换时，窗口从**当前视觉位置**继续飞向最新目标，以便不出现「先走完第一段、再瞬跳第二段」。
3. 作为一个用户，我想让动画中途开始拖拽/切 Space/关窗时窗口按最新目标落位、不回弹，以便操作不被打断感。
4. 作为一个用户，我想让重窗口（大窗口、慢 App）自动降帧而不是卡顿，以便大窗口上也不掉链子。
5. 作为一个用户，我想让多窗口同时变化时分摊写入、整体时长可接受，以便交换两个大窗口时不会一个跟一个拖。
6. 作为一个用户，我想让无法动画的窗口（拒绝写入、被钳制、最小尺寸）直接落位并留下诊断，以便失败可见但不挡住操作。
7. 作为一个用户，我想让动画结束后的终帧可靠：回读偏离时有一次有界核对，以便不留下半格错位。
8. 作为一个用户，我想让 `Instant` 写入真的瞬时落位（不再出现「position 写成功但没动」），以便 park/restore/替身落位可靠。
9. 作为一个用户，我想让 `windowFrameAnimation = false` 与 `layoutTransitionAnimation = false` 仍然一键关掉所有动画，以便排障与低配环境。
10. 作为一个用户，我想让动画期间的输入不被拦截、Overlay 不出现常驻图层，以便不改变既有交互契约。
11. 作为一个维护者，我想让「过渡意图」与「逐帧推进」分离（布局趟只决定目标，engine loop 只推进帧），以便两边都可以确定性测试。
12. 作为一个维护者，我想让节拍参数集中在一处（domain 的呈现常量），以便调参不改代码结构。
13. 作为一个维护者，我想让 `EUI` 不再被当作开关依赖，以便不再背着「静默失败的前提」。

## 实现决策

### A. 写入形态

- `TransitionKind::Animated` 的语义从「携带动画意图、由应用插值」改为「由引擎逐帧插值写到目标」；`Instant` 不变。
- 布局趟（`LayoutPresentation::decide` 与 `layout/effect.rs`）仍然只决定**目标帧 + 过渡意图**，不产生逐帧写入；逐帧推进在 engine loop 的 `on_tick` 里。
- 逐帧写协议：每 tick 对每个在飞窗口**只写变化的轴**；两轴都变时按 `size → position → size` 三步（沿用 Hammerspoon/Amethyst 的既有原语，规避「大跳 position 被 relayout 覆盖」）。`Instant` 写入同样改用这套三步协议。
- 每 tick 的写入集合受**预算**约束：按上一 tick 实测单窗耗时给下一 tick 分配（默认上限 2 个窗口/2 次写；超出顺延到下一 tick，不丢帧不叠加）。

### B. 时间线与节拍

- 时间基准：绝对时刻（`on_tick` 的时间戳），插值参数 = `(now - start) / duration`，缓动默认 `ease-out-cubic`。
- 时长与缓动来自 `spool-domain::presentation` 的新 `FrameAnimationSpec`（时长默认 220ms、缓动曲线族、每 tick 写预算、允许的帧率区间 30–120Hz），由现有 `layoutTransitionDurationMs` / `windowFrameAnimation` / `layoutTransitionAnimation` 配置驱动（语义对齐，不新增配置键，除非实现发现必要——那要先问我）。
- **自适应调频**：按每帧实测写入耗时升降频（连续 N 帧超预算降档、连续 M 帧有余量升档），上限取屏幕刷新率；调频参数是 domain 常量，不是平台状态。慢帧不补帧（丢帧优先，时长不延长）。

### C. 打断与 retarget

- **在飞时的新目标**：以**当前视觉帧**（`window_server_frame` 单窗读数）为新起点重新插值，不先落位、不回弹；`from` 取不到时退回「完成当前段再从终帧起新段」并出诊断。
- **打断即停止**：slot 拖拽 / Split 拖拽开始、窗口消失/最小化/隐藏/终止/遗忘、tiling 关闭、离开可见 Space、stand-in 控制动作、Monocle 进入/退出 —— 立即停止该窗口的在飞动画，交给既有路径按最新目标处理。
- 与既有 `staged_animated`（双轴两段串行）的关系：**由本机制取代并退役**；`tween 豁免` 改为「动画期间引擎不重写该窗口」的守卫；`TweenSettleCheck` 保留为**动画结束后的落位核对**（仍只补偏离的轴、仍 `Instant`）。

### D. 结束与失败

- 末帧写目标帧后回读（既有 AX 读与 `window_server_frame` 两条路径择一，按成本选）；偏离则在有界次数内补写（沿用 `CLAMPED_RETRY_LIMIT` 语义），仍偏离则出一次诊断并停止。
- 写失败/被钳制（`WindowWriteError`、尺寸被 limits 改）→ 直接落位、出诊断、不死循环；**本票不做按 App 的怪癖表**，只做这条通用降级。

### E. 平台与既有契约

- `AXEnhancedUserInterface` 不再作为动画开关依赖：删除 `apply_animation_intent` 里「Animated 不清 EUI / Instant 清 EUI」的二分，`Instant` 也不再依赖关 EUI（改为三步协议）；`with_enhanced_ui_disabled` 的「set false 失败被丢弃、恢复失败被读回值掩盖」必须修成**真实成功判定**（当前本机恒失败，要出有界诊断一次而不是每次静默）。
- 平台侧仍然不持有定时状态：所有节拍由 engine loop 提供 `now`，平台只提供 `write_window_frame(window, frame, axes)` 与只读查询。
- 不进 `input_shape`、不新建窗口、不引入新的事件源（ADR-0014 / ADR-0038 不变）。

## 测试决策

- **纯函数**：插值（起终点、缓动、clamp）、轴分类（只移动/只缩放/双轴）、每 tick 预算分配（多窗口顺延）、调频升降档判定、retarget 起点选择（有视觉帧 / 无视觉帧两条）。
- **host 测试**（复用 `world.write_axes` / `host.on_tick()` / `window_server_frames` / `TestWorld::window_server_unreadable`）：一次 220ms 动画在 on_tick 序列上的**写入次数与帧序列**（不逐帧断言时间戳，只断言单调推进与终帧）、双窗交换的分摊、打断即停止、末帧核对与有界补写、`windowFrameAnimation=false` 时零逐帧写。
- **E2E**：`scripts/test-e2e.py` 的相关断言语义（动画意图 → 写入次数）更新；不新增真机脚本。
- **真机项**（`待人工验收`）：统一时长与缓动的观感；大窗口/慢 App 的降帧是否可接受；两窗交换的同步性；retarget 从当前视觉位置续飞；打断不回弹；`Instant` 三步协议的真实落位。

## 不在范围内

- 截图纹理路线（yabai 式代理窗口）与替身路径的重写。
- 按 App 的怪癖表与更细的降级策略（后续票，先看本路线在常用 App 上的表现）。
- 拖拽跟随动画（仍由替身/直写既有路径承担）。
- 时长/缓动的用户配置项扩展（先固定常量 + 现有三个配置键的语义）。
- Monocle 与焦点环的动画细节（各自票内处理）。

## 票拆分

- `issues/01-instant-three-step-and-eui-truth.md` — `Instant` 写改三步协议 + `with_enhanced_ui_disabled` 真失败可见（独立 bug 修复，无阻塞）。
- `issues/02-frame-animator-core.md` — 逐帧动画引擎（时间线、插值、预算分摊、调频、结束核对、打断停止）+ 布局过渡接入并退役 `staged_animated`。阻塞于 01。
- `issues/03-retarget-from-visual-frame.md` — 在飞改目标以当前视觉帧续飞 + 无视觉帧兜底。阻塞于 02。
- `issues/04-degradation-and-diagnostics.md` — 通用降级与诊断（写失败/钳制/读不到），并把真机项登记进 `docs/agents/real-machine-regression.md`。阻塞于 02。
- `issues/05-adr-and-real-machine.md` — ADR 落档（新 ADR + 修订 ADR-0044 双路径）与真机验收关单。阻塞于 02、03、04。

> 文档（新 ADR 与 GLOSSARY）先于实现落地：由 `/w-domain-modeling` worker 按本 spec 的 §实现决策 B/C/D 写条文，合入后再从干净 main 派 `01`，之后按阻塞顺序推进。

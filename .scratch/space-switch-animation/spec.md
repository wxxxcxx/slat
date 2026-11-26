# Space 切换动画

> **Status:** `ready-for-agent`
> **来源：** owner 要求「Space 切换默认播放 macOS 系统过渡动画，且可配置」。真机原型已完成并合入 main（[prototype.md](./prototype.md)，40 次试跑）；本 spec 只写可交付的文档，实现从干净 worktree 另起。
> **决策记录：** [ADR-0033](../../docs/adr/0033-space-switch-goes-through-a-system-transition.md)（Space 切换走系统真实过渡；本功能修订其「配置要求动画」一节）。
> **相关决策：** [ADR-0036](../../docs/adr/0036-config-normalizes-to-a-plain-data-document.md)（配置归一为纯数据文档）、ADR-0032（新事实优先）、ADR-0034（快照事实按显示中的 Space 取得）。
> **前置阅读：** [prototype.md](./prototype.md)、`AGENTS.md` 的「门禁与证据」「真机」「Engineering rules」、`docs/agents/feature-slices.md`、`docs/agents/real-machine-regression.md`、`.scratch/window-rules/spec.md` 与 issues 01/02。
> **术语：** 沿用 `GLOSSARY.md` 的 **Space Switch**、**Synthesized Space Transition**、**Displayed Space Set**、**Known Space**；本 spec 不引入第二套叫法。

## 问题陈述

今天用户按 `switchSpace` 热键切 Space 时只看到瞬时跳变：合成手势只发一组 `began→changed→ended`、progress 固定 ±0.1（[原型 §推荐参数](./prototype.md#推荐参数供实现票直接照做) 证实这只会得到静止的中间偏移，不是动画）。ADR-0033 早已写下「配置要求动画时合成 `Ctrl+Fn+←/→`」的通道，代码里也有 `post_animated_space_shortcut`，但没有配置键、没有任何调用方，用户无法选择。另一个方向——让 macOS 播放可调时长的过渡——在原型里已经跑通（easeInOut、T=120/250/400 都有连续可见动画），但同样没有产品接线。用户既拿不到系统顺滑度，也拿不到可调时长，只能接受瞬时切换。

## 解决方案

给 **Space Switch** 增加两个普通的纯数据配置键，走 ADR-0036 的既有归一化管线（JSON / TOML / YAML / Lua 任意前端 → 唯一校验器 → `LayoutConfig`）：

- `spaceSwitchAnimation`：显式枚举 `"system" | "stretch" | "instant"`，**默认 `"system"`**。
- `spaceStretchDurationMs`：整数毫秒，**默认 `250`**，只对 `"stretch"` 生效；范围 `0..=1000`。

三种模式互斥且只有一个枚举键，避免 `animation=true, duration=0` 之类的组合歧义。默认值从今天的瞬时改为系统动画是 **owner 明确要求的有意行为变更**：升级后不写任何配置的用户会看到 macOS 系统过渡（原型实测约 600 ms、菜单栏 distinctX 70–76），而不是瞬时跳变；想回到旧手感的用户显式配 `"instant"`。

三种模式都沿用 ADR-0033 的 **Synthesized Space Transition**：合成输入让 macOS 自己做过渡，保留既有读回判据（current Space 到达目标 + 没有两个不同 Space 的 WindowServer 菜单栏同时 on-screen）、2 秒 deadline、Accessibility 前置、无私有 set 降级。`"instant"` 指「不刻意拉伸动画」，**不是**绕过系统过渡；其实际观感以原型基线为准（T=0 时仅有 1 帧瞬态、读回约 69–79 ms）。

## 用户故事

1. 作为一个日常在多个 Space 间来回切换的用户，我想默认就看到 macOS 自己那套顺滑的 Space 过渡，以便感知「我去哪了」而不是屏幕一闪。
2. 作为一个习惯了瞬时切换的用户，我想写 `spaceSwitchAnimation = "instant"` 回到原来的手感，以便升级不带走我的肌肉记忆。
3. 作为一个偏好轻快但仍有动画的用户，我想写 `spaceSwitchAnimation = "stretch"` 并把时长设成 120 ms，以便动画不拖慢我的连续切换。
4. 作为一个做演示的用户，我想把 `spaceStretchDurationMs` 设为 400，以便观众看得清每个 Space 的来去。
5. 作为一个用 JSON / TOML / YAML 写配置的用户，我想这两个键像其它配置项一样被同一校验器接受，以便四种格式的语义完全一致。
6. 作为一个写了非法值的用户，我想 `spool config check` 报出字段路径与位置并让整份配置回退到随包默认，以便我不会在半生效的配置下困惑。
7. 作为一个从旧版本升级的用户，我想在 `spool config effective` / `config show` 里看到新的默认枚举与时长，以便知道系统动画是默认的、以及我用的是哪种模式。
8. 作为一个 Space 切换失败的用户，我想得到明确的失败诊断，而不是被降级到私有 set 后看见两个 Space 叠在一起。
9. 作为一个跨两个 Space 连续切换的用户，我想一次命令里的 delta=2 不叠成两段动画或两倍等待，以便切换耗时可预期。
10. 作为一个关心无障碍的用户，我想三种模式在未授权 Accessibility 时一致地报告不可用，以便我知道该去系统设置里授权而不是以为动画坏了。
11. 作为一个验证这一功能的人，我想有一份真机 case 对三种模式分别记录中间帧、读回结果与双菜单栏判据，以便确定性测试不被误当成真机通过。
12. 作为一个尚未改键的用户，我想知道系统快捷键设置对 `"system"` 模式的影响边界，以便不被文档里过时的「关闭快捷键会失败」误导。

## 术语

- **Space Transition Mode（Space 过渡模式）**——`spaceSwitchAnimation` 的一个枚举值（`system` / `stretch` / `instant`），描述一次 Space Switch 用什么方式合成过渡；不是「动画开关」布尔值。
- **System Transition（系统过渡）**——`system` 模式：合成 `Ctrl+Fn+←/→`，macOS 播放自己的过渡动画（原型实测约 600 ms，delta=2 合为一段）。
- **Stretched Swipe（拉伸 swipe）**——`stretch` 模式：把 `began + N×changed(递增 progress) + ended` 按配置时长投递，macOS 播放可控时长的过渡；不是静止的中间偏移。
- **Instant Switch（瞬时切换）**——`instant` 模式：沿用今天的单组 `began→changed→ended`（progress ±0.1）；仍走系统过渡与读回判据。

## 配置契约

### 键设计

| 键 | 类型 | 默认 | 允许值 | 语义 |
| --- | --- | --- | --- | --- |
| `spaceSwitchAnimation` | string enum | `"system"` | `"system"` / `"stretch"` / `"instant"` | 唯一模式选择键；三值互斥 |
| `spaceStretchDurationMs` | integer | `250` | `0..=1000`（含端点） | 仅 `stretch` 模式使用；单位毫秒 |

顶层字段沿用 camelCase（ADR-0036），与现有配置 1:1 容纳。四种前端写法示例：

```lua
spaceSwitchAnimation = "stretch"
spaceStretchDurationMs = 250
```

```json
{ "spaceSwitchAnimation": "stretch", "spaceStretchDurationMs": 250 }
```

```toml
spaceSwitchAnimation = "stretch"
spaceStretchDurationMs = 250
```

```yaml
spaceSwitchAnimation: stretch
spaceStretchDurationMs: 250
```

### 校验与失败行为

- **一个校验器**：只扩展 `spool-config` 的 `validate.rs`，让四种前端得到同一个 `LayoutConfig`；`spool-domain` 定义枚举与范围常量，不新增第二份运行时默认。
- **未知字段**：沿用 windows-rules 票 01/02 的约定——**顶层未知字段忽略**，对象/条目子树内的未知字段报错。本功能的两个键都是顶层标量，因此拼错的顶层键（如 `spaceSwitchAnimaton`）按「忽略」处理，落到默认 `"system"`；这一点要写进 `config check` 的诊断提示或文档，避免用户以为已生效。
- **错误格式**：沿用现有 `ConfigError`，规范格式给 `file:line:col`，Lua 给 `config.lua:<line>`，都带字段路径（如 `spaceSwitchAnimation`、`spaceStretchDurationMs`）。
- **整份回退**：任一错误（非法枚举、非整数、超范围）导致整份配置回退到随包默认，而不是只把出错字段用默认值填回去。
- **错误文案（确定性测试可断言的部分）**：
  - 枚举：`expected one of system, stretch, instant, found "<value>"`
  - 时长：`expected an integer from 0 through 1000, found <value>`（非整数走既有的 `whole_number` 报错）
- **范围理由**：原型只验证了 T=120/250/400 三个点；`0` 作为 `stretch` 的合法值等价于「不刻意拉伸」（接近今天瞬时基线，原型 T=0 读回 69–79 ms）。`1000` 是保守上界：原型最慢一次落地 552 ms（T=400, flat）仍在 `SWITCH_DEADLINE`=2 s 内，1000 ms 留有余量但未实测，**属于开放问题**（见下）。超过上界按上述错误整份回退，不做夹取（clamp）。
- `spaceStretchDurationMs` 在 `system` / `instant` 模式下被校验、被 `config effective` 显示，但不影响那两种模式的行为；不引入「duration=0 自动变 instant」的隐式语义。

## 三种模式语义

所有模式共享同一入口、步数计算与读回判据（ADR-0033）：

1. 读显示器 Space 顺序，算目标相对当前的下标差 `delta`；目标不在该显示器列表里或当前 Space 不可读 → `Unsupported`；`delta == 0` 且复合状态正常 → `Noop`，仍有残留菜单栏 → `Failed`。
2. Accessibility 未授权 → `Unsupported`，三种模式一致。
3. 按模式合成事件；事件构造失败 → `Unsupported`；无静默降级。
4. 有界等待（2 s）直到读回两条判据成立 → `Switched`；超时或读取失败 → `Failed`（ADR-0032：读不到不是「没变化」）。

模式差异只在第 3 步：

| 模式 | 合成事件 | 原型观测 | 失败边界 |
| --- | --- | --- | --- |
| `system`（默认） | 合成 `Ctrl+Fn+←/→`（`HIDEventTap`），每 delta 一组 key down/up、间隔 <1 ms；标志置位而非合并 | distinctX 70–76 / 25 帧 / 约 490–530 ms 中间帧；总耗时 590–625 ms；delta=2 合为一段连续动画 | symbolic hotkey 79/81 被禁用后**仍然成功切换**（原型实测）；改键场景未实测 → 待人工验收 |
| `stretch` | `began + N×changed + ended`，`N = round(durationMs / 16)`，间隔 16 ms；`progress(i) = direction × 0.9 × (0.5 − 0.5·cos(π·i/N))`，i=0..N；ended 的 progress 取最后一步值、velocity_x 保持 `direction × 9999` | T=250, delta=+1：distinctX 33–34 / 11 帧 / 201–216 ms，落地 280–287 ms；T=400 时 distinctX 51–56、落地 433–552 ms | progress 必须递增到接近 0.9：恒定 0.1 只得到静止偏移（原型的 flat 曲线 distinctX 4–8）；当前构造未测自然滚动关闭的机器 |
| `instant` | 今天的单组 `began→changed→ended`，progress 固定 ±0.1 | T=0 基线：仅 1 帧瞬态、读回 69–79 ms | 与今天的失败语义完全相同 |

**delta > 1 的公共语义**：`system` 由系统合并成一段动画（总耗时不随 delta 加倍）；`stretch` 每个 Space 各发一组、组间 `usleep(30_000)`，**不叠加时长**（T=250, delta=2 实测 344 ms），原型只跑过一次 easeInOut 的 delta=2，重复稳定性属于开放问题。三种模式都不因 delta 改变读回判据或 deadline。

**原型片段（精确表达 stretch 决策，来自 prototype.md 推荐参数）**：

```text
direction = delta > 0 ? -1 : +1            // 自然滚动开启
steps = round(durationMs / 16)             // 16 ms ≈ 60 Hz
progress(i) = direction * 0.9 * (0.5 - 0.5 * cos(pi * i / steps)), i = 0..steps
ended.progress = progress(steps)           // ≈ 0.9 * direction
ended.velocity_x = direction * 9999.0      // 改成 1e-4 会黑屏落地
```

先预构建全部事件再投递，避免半途失败留下 partial gesture。

## 实现决策

- **配置键落在 `LayoutConfig`**：`spool-domain` 增加显式枚举（建议名 `SpaceSwitchAnimation`，字符串形式 `system`/`stretch`/`instant`）与时长字段；`spool-config` 的 `validate.rs` 解析并校验，默认值由 `LayoutConfig::default()` 单点定义；`default.lua` 显式写出 `spaceSwitchAnimation = "system"` 与 `spaceStretchDurationMs = 250` 作为随包默认的可见文档（仍是唯一运行时默认）。
- **传输 seam 尽量少、尽量高**：现有 `SpaceSwitching::switch_space(space, display)` 是唯一的平台入口；实现票只把它后面的私有函数从布尔 `animate` 改为明确的模式参数，不新增第二个 trait、第二个 RPC 或第二份读回逻辑。daemon 侧 `EngineHost::switch_display_to_space` 从 `LayoutConfig` 取模式并传给 `SystemDesktop`，fake `TestDesktop` 继续用 `space_switch_requests` 断言，不记录模式以外的实现细节。
- **`skylight` 的改动范围**：`dock_swipe_steps` 接受时长并生成递增 progress 的步骤；`post_native_space_gesture` 保持「先构建后投递」；`post_animated_space_shortcut` / `space_shortcut` 作为 `system` 通道原样复用；`switch_space_with_transport` 的布尔 `animate` 换成模式枚举，其它分支不动。不引入降级路径，不改 `SWITCH_DEADLINE`。
- **默认值变更**：`switch_space` 的调用方从今天的「总是非动画 swipe」变为「按配置选择，缺省 system」。这是有意的行为变更，不需要兼容开关；`instant` 就是兼容出口。
- **ADR 落地**：票 03 修改 ADR-0033 的「配置要求动画」一节为三模式设计，并修正两处与原文不符的实测事实（见下）。ADR 的 `Status` 保持 `Accepted`，追加修订日期与本 spec 指针。
- **文档与实现分开**：本 spec / ADR / 票在 `wxxxcxx/spec-108-space-anim` 上单独提交；实现从干净 worktree 另起分支，按票的 `Blocked by` 顺序推进。本轮不碰 `crates/`、`scripts/`、Swift，不跑真机。

### 原型推翻的既有文档事实（写进 ADR-0033）

1. ADR-0033 原文写「动画路径依赖 `Ctrl+Fn+←/→` 快捷键仍可用；用户改键或关闭时读回校验失败，按失败处理」。原型实测：把 `com.apple.symbolichotkeys` 的 79/81 `enabled` 改为 0（已用 `defaults read` 确认），合成 chord **仍然成功切换**（603/580 ms、读回 `Switched`、无双菜单栏）。**因此不得声称「快捷键关闭会被读回判据捕获」**；改键场景未实测，列为待人工验收。
2. 拉伸 swipe 的 progress 必须递增到接近 0.9；恒定 0.1（当前产品值）只得到静止的中间偏移（flat 曲线 distinctX 4–8），不是平滑动画。

## 测试决策

**什么算好测试**：只断言外部可观察行为——配置加载结果、错误文本与回退范围、平台收到的模式参数、事件序列的 progress 曲线与 ended 参数；不测私有字段布局、不把内部 helper 的调用次数当契约。

**Seam（复用优先，理想是单一 seam）**：

1. **配置归一 seam（复用 `spool-config` + `spool-domain`）**：四种前端写同一份语义 → `LayoutConfig` 逐字段相等；非法值 → 整份回退、错误带位置/路径；默认值断言。windows-rules 票 01/02 的 parity 与回退测试是先例。
2. **平台事件 seam（复用 `dock_swipe_steps` 的纯函数性质）**：表驱动断言不同时长下的步数、progress 单调递增、末值 ≈0.9×direction、ended 的 velocity 与 progress；flat/常量 progress 必须有测试钉住「不允许回退」。不需要新 seam。
3. **daemon 集成 seam（复用 `TestDesktop` / `space_switch_requests`）**：写不同模式配置 → 触发 `switchSpace` → 断言 fake 收到切换请求、引擎 Space/Focus 更新、失败时不变；不拉真实 WindowServer。
4. **真机 seam（复用 `RM-SPACE-001`，由票 04 扩展或新增 case）**：三种模式各自的中间帧（菜单栏 x 的 distinctX / frames）、读回、双菜单栏判据；配置读回用 `spool config effective`。

**测试范围**：`cargo test -p spool-domain -p spool-config -p spool-platform -p spool-daemon`（票内按受影响 crate 分别跑）；`cargo fmt --all`；提交前 `./scripts/check`。不跑 cargo/swift 全量（本次只写文档），不跑真机（原型数据已足够，缺失事实进开放问题）。

**真机判据底线**：ADR-0033 的两条判据必须进入 case；只看 current/active Space 会在部分写入的坏实现上继续通过。`system` 模式的中间帧应 ≈70 distinctX / 25 帧 / ~500 ms；`stretch` T=250 应 ≈33 distinctX / 11 帧 / ~200 ms；`instant` 只有 1 帧瞬态。读不到或环境不满足时记 `BLOCKED` / `UNVERIFIED`，不写 PASS。

## 验收策略

1. **确定性**：四种配置格式对两个新键 parity；非法枚举/非整数/超范围各一条，整份回退并带位置；默认值与 250 ms 常量不漂移；事件序列纯函数测试；daemon fake 断言默认走 `system`、显式 `instant` 走旧通道；`./scripts/check` 通过。
2. **文档**：ADR-0033 三模式 + 两处事实修正落地；spec 与票的 `Status:` / `Blocked by:` / `Requires:` / 验收项齐全；票 04 的真机项保持 `待人工验收` 且未勾选。
3. **真机（待人工验收，不在本轮执行）**：由票 04 在 `multi-space` 环境跑 `RM-SPACE-001` 扩展或新 case，逐模式记录证据 JSON；`system` 的改键场景单独列为人工验收项。

## 不在范围内

- **不改读回判据、不引入降级路径**：ADR-0033 的判据与「失败向前」原样保留；私有 set 仍禁止。
- **不实现**：本轮只产出 spec / ADR / 票；任何 `crates/`、`scripts/`、Swift 改动留给实现票。
- **不跑真机**：原型数据为唯一权威真机来源；缺失事实写进开放问题，不由本轮补跑。
- **不做快捷键映射、RPC 命令、新 UI**：只用现有 `switchSpace` 热键与 `space switch` 命令；`spool config show/effective/path/check` 只补新键的显示。
- **不做配置热重载**：与 ADR-0036 一致，配置仍在启动时读一次。
- **不改 `default.lua` 以外的运行时默认来源**：不新增第二份默认文件，不自动创建用户配置。
- **不处理其它 item**（#101 / #86 / #82 等）。
- **不承诺 `1000` ms 上界的真机观感**：只是保守校验上界，未实测。

## 开放问题（实现票按推荐默认执行，除非 owner 改判）

| # | 问题 | 推荐默认 | 依据 |
| --- | --- | --- | --- |
| Q1 | `1000` ms 上界是否真机可用？原型只测到 400 ms | 保留 `0..=1000` 作为校验范围，票 04 的真机 case 只测 120/250/400 与 0；1000 记为未实测 | 原型 §环境问题与限制 |
| Q2 | `spaceStretchDurationMs = 0` 在 `stretch` 下是否真等价于 `instant`？ | 按等价处理（steps=0 时退化为单组事件），但不引入隐式模式切换；票 02 加一条纯函数测试 | 原型 T=0 基线 |
| Q3 | 自然滚动关闭的机器上 stretch 方向是否正确？ | 原型只测默认开启；沿用既有方向常量，票 04 记一条 `待人工验收` | 原型 §推荐参数「额外处理」 |
| Q4 | `system` 模式在用户改键后是否仍切换？ | 不改读回判据；列为人工验收，文档只记录「禁用仍成功，改键未测」 | 原型 §问题 4 |
| Q5 | delta=2 的 easeInOut 稳定性（原型只跑一次） | 票 04 重复三次；不因此改「不叠加时长」语义 | 原型 §环境问题与限制 |

## 补充说明

- **为什么枚举而不是两个布尔**：`animation=true, duration=0` 与 `animation=false, duration=250` 都是歧义组合；一个显式枚举让 `config effective` 的输出就是用户的意图，也让校验器只报一个错误路径。
- **为什么默认改成 `system`**：owner 明确要 macOS 自带的过渡观感；原型证实 chord 的中间帧平滑度（70+ distinctX）是 stretch 的两倍以上。旧瞬时手感由 `"instant"` 显式保留，不是被删除。
- **为什么 `system` 不依赖快捷键设置做判据**：原型已推翻「关闭即失败」的假设；按未实测的假设加判据只会制造假失败。改键场景留给人工验收。
- **为什么拉伸曲线必须到 ~0.9**：这是原型唯一区分「平滑动画」和「静止偏移」的变量；把它做成可调但允许常量 0.1 会重新引入 ADR-0033 之前的产品缺陷。
- **为什么票按 01 → 02 → 03, 04 切**：01 打通配置到平台的 seam（确定性），02 再把 stretch 的事件序列做实（纯函数确定性），03 接上 `system` 通道并切换默认值（用户可见的完整闭环 + ADR 落地），04 是真机证据，依赖前三张的模式真已可用。每张都是纵向闭环，不按 crate 横向切。

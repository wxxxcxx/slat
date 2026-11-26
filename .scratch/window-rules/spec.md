# 窗口规则（Window Rules）与规范配置文档

> **Status:** `ready-for-agent`
> Owner 已于 2026-11-26 采纳[开放问题](#开放问题待-owner-拍板)的全部推荐（见 [open-questions.md](./open-questions.md)）；票 03/04 已交付并附真机证据，05/06 待做。
> **来源：** owner 指定为下一个功能（「新开窗口自动落到该去的地方，而不是每次手拖」）；参考 i3 `for_window` 与 yabai rules；owner 追加硬约束「配置必须收敛成 JSON / TOML / YAML 兼容的纯数据结构」。
> **决策记录：** [ADR-0036](../../docs/adr/0036-config-normalizes-to-a-plain-data-document.md)（配置归一为纯数据文档）。
> **前置阅读：** ADR-0005（Lua 配置）、ADR-0006（布局跳过与 Manual Reconcile）、ADR-0013（跨 Space 移动在读回后提交）、ADR-0016（Known Spaces 拥有 per-Space 状态）、ADR-0017（Window Chain 与 Slot Profile）、ADR-0032（新事实优先）、ADR-0033（Space 切换走系统过渡）、ADR-0034（快照事实按显示中的 Space 取得并标注代次）、多屏 spec / [ADR-0035](../../docs/adr/0035-space-display-ownership-is-derived.md)（Owner Display 推导；本 spec 的 Space index 与窗口归属复用它）。

## 问题陈述

Spool 目前只在窗口**已经出现之后**按固定规则分类：能平铺的进入当前 Space 的 Window Chain，能浮动/对话类的进入 Floating Layer，其余 Ignore。用户无法表达「这个应用的新窗口应该去第 2 个 Space 的第 1 个槽位」「这个应用永远浮动」「这个应用 Spool 完全别碰」。结果是每开一个新窗口，用户仍要手动拖到目标 Space 或手动切换层。

同时，配置的运行时契约被写成了 Lua 脚本（ADR-0005）。Lua 适合做作者前端（注释、算值、复用），但窗口规则必须是可移植、可校验、能被非 Lua 工具生成的纯数据；如果规则只能写成 Lua 函数或闭包，那么「同一份配置用 JSON/TOML/YAML 表达」就不成立，规则也无法被静态校验和诊断。

## 解决方案

引入 **Window Rule（窗口规则）**：一份有序的纯数据规则列表，在窗口**第一次被观察到**时，用 `match` 谓词匹配窗口事实，命中则执行一个原子的 `action`（指定 Space、指定 Slot、强制 Floating、或 Ignore）。规则不匹配任何窗口时，行为与今天完全一致。

规则写在一份**规范配置文档（Canonical Config Document）**里。JSON、TOML、YAML、Lua 都只是这份文档的前端：四种格式解析成同一棵纯数据，交给同一个校验器，产出同一份 `LayoutConfig` + `RuleSet`。Lua 可以继续使用算术与表构造作为作者糖，但它产出的值必须仍是纯数据；`match`/`action` 内不允许函数、闭包或条件表达式。

规则默认**只作用于启动后新出现的窗口**；已有窗口是否收编由 `windowRules.adoptExisting` 显式开启。规则裁决一次后记录在会话内，用户之后的手动操作优先，引擎不会反复把窗口拉回规则指定的位置。

## 术语

- **Window Rule（窗口规则）**——一条 `match` + `action` 的纯数据声明，在窗口首次被观察时决定其 Space、Slot、浮动资格或是否纳管。不是脚本片段。
- **Rule Match（规则匹配）**——规则的纯数据谓词；同一 `match` 内字段取 AND，规则之间按列表顺序取首个命中。
- **Rule Action（规则动作）**——命中后要求的一次结果；一个动作原子生效，不与其它命中规则逐字段合并。
- **Rule Decision（规则裁决）**——引擎对某个窗口评估规则后记录的会话内结果（命中的规则序号与动作，或未命中），以及该动作的应用状态（待应用/已应用/失败）。窗口消失或 daemon 重启后失效。
- **Canonical Config Document（规范配置文档）**——JSON/TOML/YAML/Lua 前端解析后得到的同一个纯数据结构，是唯一校验器的输入。

术语表见根目录 `GLOSSARY.md` 的「窗口规则」与「配置」两节。

## 规范配置文档

### 顶层结构

规范文档是一个对象（JSON object / TOML table / YAML mapping / Lua table）。字段名使用现有的 camelCase 配置名，现有配置项全部 1:1 容纳；新增 `schemaVersion` 与 `windowRules`。

| 字段 | 类型 | 默认 | 说明 |
| --- | --- | --- | --- |
| `schemaVersion` | 整数 | `1` | 省略视为 1；出现未知版本时整份回退 |
| `spacePadding` | `{top,bottom,left,right: number ≥ 0}` | `6/6/6/6` | 现有 |
| `containerPadding` | `number ≥ 0` | `6` | 现有 |
| `loopHz` | `integer 1..120` | `60` | 现有 |
| `floatingMoveStep` | `number > 0` | `24` | 现有 |
| `offscreenCorner` | `"bottomLeft" \| "bottomRight" \| "left" \| "right"` | `"bottomRight"` | 现有 |
| `snapshotRefreshIntervalMs` | `integer` | `500` | 现有 |
| `minContainerSize` | `{width, height: number}` | `80×80` | 现有 |
| `windowCornerRadius` | `number` | `10` | 现有 |
| `backdrop` | 对象（见 `default.lua`） | 现有默认 | 现有 |
| `standinControls` | `{enabled, blur: bool}` | `true/true` | 现有 |
| `focusWrapping` | `"off" \| "on" \| "force" \| "workspace"` | `"off"` | 现有 |
| `ratioPresets` | `number[1..]`，严格递增且 `0.1..=0.9` | 现有默认 | 现有；规范文档用十进制字面量 |
| `ratioStep` | `number`，`0 < x < 1` | `0.05` | 现有 |
| `keys` | `KeyBinding[]` | `[]`（内置默认） | 现有；默认文件写 50 条 |
| `windowRules` | `{enabled, adoptExisting, rules}` | 见下 | 新增 |

`windowRules`：

| 字段 | 类型 | 默认 | 说明 |
| --- | --- | --- | --- |
| `enabled` | `bool` | `true` | 全局 kill switch；`false` 时任何规则都不裁决、不应用 |
| `adoptExisting` | `bool` | `false` | daemon 启动时是否对已存在的可见窗口求值一次规则 |
| `rules` | `WindowRule[]` | `[]` | 有序规则列表；顺序即优先级 |

`WindowRule`：

| 字段 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `name` | 非空字符串 | 否 | 诊断用；出现时必须唯一 |
| `match` | 对象 | 是 | 非空；字段之间 AND |
| `action` | 对象 | 是 | 非空；见「动作」 |

### 完整 JSON 示例

（键位只示两条；`default.lua` 的 50 条默认绑定在规范格式里的写法相同。）

```json
{
  "schemaVersion": 1,
  "spacePadding": { "top": 6, "bottom": 6, "left": 6, "right": 6 },
  "containerPadding": 6,
  "loopHz": 60,
  "floatingMoveStep": 24,
  "offscreenCorner": "bottomRight",
  "snapshotRefreshIntervalMs": 500,
  "minContainerSize": { "width": 80, "height": 80 },
  "windowCornerRadius": 10,
  "backdrop": {
    "enabled": true,
    "focus": { "background": "none", "border": "white" },
    "dragSource": { "background": "none", "border": "white" },
    "dragTarget": { "background": "none", "border": "accent" },
    "dragTargetActive": { "background": "none", "border": "white" },
    "splitResize": { "background": "accent", "border": "accent" },
    "maximized": { "background": "none", "border": "accent" }
  },
  "standinControls": { "enabled": true, "blur": true },
  "focusWrapping": "off",
  "ratioPresets": [0.2, 0.3333333333333333, 0.382, 0.5, 0.618, 0.6666666666666666, 0.8],
  "ratioStep": 0.05,
  "keys": [
    { "chord": "alt+r", "action": "reconcile" },
    { "chord": "alt+h", "action": "focusLeft" }
  ],
  "windowRules": {
    "enabled": true,
    "adoptExisting": false,
    "rules": [
      {
        "name": "system-settings-untouched",
        "match": { "bundleId": "com.apple.systempreferences" },
        "action": { "ignore": true }
      },
      {
        "name": "chat-on-space-2-slot-1",
        "match": { "bundleId": "com.tinyspeck.slackmacgap" },
        "action": { "space": { "index": 2 }, "slot": 1 }
      },
      {
        "name": "finder-windows-float",
        "match": { "appName": "Finder", "titleRegex": " - Finder$" },
        "action": { "floating": true }
      },
      {
        "name": "terminal-first-window-on-space-3",
        "match": { "bundleId": "com.apple.Terminal", "firstWindowOfApp": true },
        "action": { "space": { "id": "3987" }, "slot": 1 }
      }
    ]
  }
}
```

### 等价 TOML

同一份文档的 TOML 写法（`match`/`action` 用 inline table；所有顶层字段 1:1 对应）：

```toml
schemaVersion = 1
containerPadding = 6
spacePadding = { top = 6, bottom = 6, left = 6, right = 6 }
loopHz = 60
floatingMoveStep = 24
offscreenCorner = "bottomRight"
snapshotRefreshIntervalMs = 500
minContainerSize = { width = 80, height = 80 }
windowCornerRadius = 10
focusWrapping = "off"
ratioPresets = [0.2, 0.3333333333333333, 0.382, 0.5, 0.618, 0.6666666666666666, 0.8]
ratioStep = 0.05

[[keys]]
chord = "alt+r"
action = "reconcile"

[windowRules]
enabled = true
adoptExisting = false

[[windowRules.rules]]
name = "system-settings-untouched"
match = { bundleId = "com.apple.systempreferences" }
action = { ignore = true }

[[windowRules.rules]]
name = "chat-on-space-2-slot-1"
match = { bundleId = "com.tinyspeck.slackmacgap" }
action = { slot = 1, space = { index = 2 } }

[[windowRules.rules]]
name = "finder-windows-float"
match = { appName = "Finder", titleRegex = " - Finder$" }
action = { floating = true }
```

### 等价 YAML

```yaml
schemaVersion: 1
containerPadding: 6
spacePadding: { top: 6, bottom: 6, left: 6, right: 6 }
loopHz: 60
floatingMoveStep: 24
offscreenCorner: bottomRight
snapshotRefreshIntervalMs: 500
minContainerSize: { width: 80, height: 80 }
windowCornerRadius: 10
focusWrapping: "off"
ratioPresets: [0.2, 0.3333333333333333, 0.382, 0.5, 0.618, 0.6666666666666666, 0.8]
ratioStep: 0.05
keys:
  - chord: alt+r
    action: reconcile
windowRules:
  enabled: true
  adoptExisting: false
  rules:
    - name: system-settings-untouched
      match: { bundleId: com.apple.systempreferences }
      action: { ignore: true }
    - name: chat-on-space-2-slot-1
      match: { bundleId: com.tinyspeck.slackmacgap }
      action:
        slot: 1
        space:
          index: 2
    - name: finder-windows-float
      match:
        appName: Finder
        titleRegex: " - Finder$"
      action:
        floating: true
```

### 等价 Lua（可执行超集）

Lua 仍然是默认文件格式与作者前端。它可以算值、复用表、写注释；但 `windowRules` 子树求值后必须是纯数据：

```lua
schemaVersion = 1
containerPadding = 6
spacePadding = { top = 6, bottom = 6, left = 6, right = 6 }
ratioPresets = { 0.2, 1/3, 0.382, 0.5, 0.618, 2/3, 0.8 }
ratioStep = 0.05

keys = {
  { chord = "alt+r", action = "reconcile" },
}

windowRules = {
  enabled = true,
  adoptExisting = false,
  rules = {
    {
      name = "system-settings-untouched",
      match = { bundleId = "com.apple.systempreferences" },
      action = { ignore = true },
    },
    {
      name = "chat-on-space-2-slot-1",
      match = { bundleId = "com.tinyspeck.slackmacgap" },
      action = { space = { index = 1 + 1 }, slot = 1 }, -- 结果是纯数据 2
    },
    {
      name = "finder-windows-float",
      match = { appName = "Finder", titleRegex = " - Finder$" },
      action = { floating = true },
    },
  },
}
```

`1/3`、`1 + 1` 这类算术只是 Lua 前端的作者糖：它们求值后仍是数字，规范文档里对应 `0.3333333333333333` 与 `2`。**不允许** `title = function(window) ... end`、`action = make_action()` 返回闭包、或用 `if` 决定规则字段——校验器会把函数/闭包/线程当作非法值拒绝整份配置。

### 归一化点

所有格式走同一条管线，只有一个校验器：

```
文件字节
  → 格式识别（扩展名：init.lua / config.json / config.toml / config.yaml|yml）
  → 格式解析：JSON / TOML / YAML 解析器，或 Lua 求值后读全局表
  → ConfigValue（受限纯数据树：null/bool/number/string/array/object）
  → 规范文档校验（schemaVersion、已知字段、类型、范围、规则语义、正则编译）
  → LayoutConfig + RuleSet + KeyBinding[]
  → 引擎（不可变快照）
```

- **Lua 前端只多做一步**：求值脚本，把全局字段（或 `return` 的表）组装成同一棵 `ConfigValue`。Lua 表里出现函数、userdata、线程，或数组/对象混用、非字符串键（数组下标除外）时，校验失败。
- **错误信息带位置**：JSON/TOML/YAML 解析错误带 `file:line:col`；校验错误带字段路径（如 `windowRules.rules[2].match.titleRegex`）并尽量附来源行列。Lua 在求值阶段有 `config.lua:<line>`；**求值后的校验没有表项行号**（Lua 表不携带源位置），只能给出 `config.lua` + 字段路径。这是 Lua 前端的固有限制，也是规范格式的收益之一。
- **整份回退不变**：任何解析或校验错误都放弃整份配置、改用随包默认，并在 stderr 打一行带位置与字段路径的错误（ADR-0005 的 all-or-nothing 语义）。
- **未知字段策略**：顶层未知字段继续忽略（向前兼容）；`keys` 条目与 `windowRules`/`match`/`action` 内的未知字段是错误（规则拼错一个字却静默不生效，比启动失败更难诊断）。
- **默认文件仍是唯一来源**：随包默认继续是 `crates/spool-config/resources/default.lua`，不新增第二份运行时默认；JSON/TOML/YAML 等价片段只是文档与 `config show --format` 的展示，不与默认文件形成双源。是否把默认迁移成规范格式见 Q13。

## 窗口规则模型

### 匹配键（v1）

同一 `match` 内所有字段取 AND。没有 OR、没有否定；需要组合时写多条规则。

| 键 | 类型 | 事实来源 | 说明 |
| --- | --- | --- | --- |
| `bundleId` | string | 新增：按 pid 读 `NSRunningApplication.bundleIdentifier` | 精确匹配；应用改名不影响 |
| `appName` | string | `Window.app_name`（CG owner name） | 精确匹配 |
| `title` | string | AX `LiveWindow.title`（当前事实） | 精确匹配 |
| `titleRegex` | string | 同上 | Rust `regex` 语法；加载时编译，非法即整份回退 |
| `subrole` | string | AX `LiveWindow.subrole` | 精确匹配，如 `"AXStandardWindow"` |
| `firstWindowOfApp` | bool | First Seen Sequence + pid | 见 Q15；推荐「该 pid 在本会话首个被观察到的窗口」 |
| `fullscreen` | bool | AX `is_full_screen` | 全屏窗口通常不可写，动作会延后（Q16） |
| `minimized` | bool | AX `is_minimized` | 同上 |

`role`、窗口尺寸（`width`/`height`/`minWidth`/`maxWidth`）不在 v1：前者当前不在 `LiveWindow` 事实里；后者在窗口首次出现时往往是应用默认值或被显示器夹取，不能稳定表达用户意图。schema 先不接收这两个键（未知字段报错），避免写了却不生效。

**事实与新鲜度**：规则只对 `live_windows`（本代 current facts）求值，绝不用 `recent_window_snapshot` 的 retained AX 事实（ADR-0034）。`bundleId` 读取必须区分「读失败」（`Err`）与「应用确实没有 bundle id」（`Ok(None)`）：前者是未知，不能当作不匹配；后者是确定事实，按不匹配处理（ADR-0032「读不到 ≠ 没有」）。

`bundleId` 是 **per-pid 应用事实**。多屏票 01/02 的窗口归属与显示器提示如果也引入 per-pid 应用事实读取（pid → 应用/显示器），两者必须共用同一套 per-pid 事实缓存与读取代次，不各建一套 `NSRunningApplication` 路径。落地顺序：多屏先引入则规则票 03 依赖它；否则由规则票 03 引入并让多屏复用。该缓存的读失败仍按 ADR-0032 记为未知，不写成「没有 bundle id」或「不属于任何屏」。

`firstWindowOfApp` 的首窗事实由一个**会话级 pid → 已观察窗口**账本维护，不依赖 Window Chain / Floating Layer 的成员关系：窗口被 `ignore`（因而 `forget_window`）后仍计数，否则「首个窗口被忽略后，第二个窗口反而变成首窗」会让规则语义随分类漂移。

### 动作（v1）

| 键 | 类型 | 说明 |
| --- | --- | --- |
| `space` | `{ "id": string }` 或 `{ "index": integer ≥ 1 }` | 目标 Space；两种形式互斥 |
| `slot` | `integer ≥ 1` | 目标 Space（缺省为当前 Space）的 Window Chain 插入位置；1-based，越界夹到链尾 |
| `floating` | `true` | 强制 Floating；`false` 无意义，视为配置错误 |
| `ignore` | `true` | 完全不纳管；与任何其它动作字段互斥 |
| `follow` | `bool` | 仅与 `space` 同用；移动确认后把该窗口所属显示器切到目标 Space，默认 `false` |

校验规则：

- `action` 必须非空，且恰好是以下之一：`ignore: true`（独占），或一组布局动作（`space` / `slot` / `floating`）。
- `slot` 不能与 `floating: true` 或 `ignore: true` 同用（浮动窗口没有槽位；忽略的窗口没有动作）。
- `follow` 只能与 `space` 同用。
- `space` 的 `id` 与 `index` 必须二选一。
- `slot` 要求窗口是 tiling-eligible（标准窗口、可缩放、有标题栏）。不满足时整个动作失败并报诊断，**不**把对话/面板强行塞进槽位。
- `space` 可以作用于浮动窗口（把它作为浮动窗口迁移到目标 Space 的 Floating Layer），但此时不允许 `slot`。

`space.index` 的解析基准见 Q3：推荐按**窗口所属显示器**的 Space 顺序解析（与 `alt+digit` 的 `index` 语义一致）。窗口所属显示器**不在规则层定义**：它复用多屏 spec §1.3 的 Owner Display 推导（多屏 Q1、[多屏票 01](../multi-display/issues/01-owner-display-derivation.md)）；新窗口的 live Space 归属复用多屏 [票 02](../multi-display/issues/02-new-window-adoption.md)；跨屏移动的目标 Space、插入位置与读回语义复用多屏 Q6 与 [多屏票 05](../multi-display/issues/05-move-container-to-display.md)。规则只消费这些事实，不新增第二套 window→display 推导。该显示器不可读时回退焦点显示器；越界明确失败并报「Space index out of range」，不夹取（与现有热键路径一致）。`space.id` 是稳定标识，规则跨 Space 增删更稳；`index` 是「该显示器第 N 个 Space」的便利写法，用户重排 Space 后语义会漂移。

### 优先级与合并

`rules` 是**有序列表**，**首条命中即胜出**，动作整块生效，不做字段合并。命中后的规则不再继续匹配；后面的规则不会被部分应用。

理由：可预测、可诊断（诊断只报一个规则序号/名字）、不需要发明「特异性」排序，也不会出现「规则 A 给了 Space、规则 B 给了 Floating，合并出一个用户没写过的组合」。需要组合动作时，把它们写进同一条规则的 `action`（例如 `space` + `slot`）。用户把更具体的规则写在前面（`ignore` 通常应放最前）。

### 时机与 Rule Decision 生命周期

规则在 reconcile 管线里求值，对象是**第一次被观察到、且尚未有 Rule Decision 的窗口**：

1. 从本代 `live_windows` 与 per-pid 应用事实构造 `RuleFacts`。
2. 若窗口已有 Decision（Matched / NoMatch / Deferred / Failed），跳过；用户之后的操作已经改变了世界，规则不重放。
3. 否则按顺序求值 `rules`。三条可能：
   - **Matched**：记录命中的规则序号/名字与动作，立即在同一趟 reconcile 内应用。
   - **NoMatch**：记录 NoMatch，按今天的分类与插入逻辑继续。
   - **Unresolved**：某个必需事实读失败（bundleId `Err`、AX 事实不可读）→ 不记录 Decision，本趟按首见保守默认（ADR-0032 的 Floating）继续，下一趟重试。
4. 动作可能跨 Loop（跨 Space 移动要等 membership 读回），期间记录 `Pending`。应用成功 → `Applied`；失败 → `Failed`（终态，本会话不再重试，见 Q9）；窗口消失 → 丢弃 Decision。
5. **用户覆盖优先**：Decision 记录后，用户手动 toggle 浮动、移动到别的 Space、切层等操作不被规则撤销。规则从不重放同一窗口；`rule_class_overrides`（见下）在用户 toggle 时被清除。

Decision 是**会话内状态**，不持久化；daemon 重启后清空。配合 `adoptExisting = false`（默认），重启后的已有窗口不会被规则重新收编——这既是安全默认，也意味着一次失败/被用户覆盖的规则不会在重启后「复活」。

### Rule Facts

`RuleFacts` 是纯值：`bundle_id: Option<String>`（读失败由外层区分）、`app_name`、`title`、`subrole`、`first_seen_seq`/是否该 pid 首窗、`is_fullscreen`、`is_minimized`、以及该窗口当前的 Space/可写性。匹配函数是 `spool-domain` 里的纯函数：`RuleSet × RuleFacts → RuleDecision`，不读系统、不写窗口，可用表驱动测试。

### 动作的应用路径

- **ignore**：写入会话级 `rule_class_overrides[window] = Ignored`，从 Window Chain / Floating Layer 移除并 `forget_window`；后续 reconcile 先看 override，不会被分类器重新拉回 Tiled。用户手动 toggle 该窗口时清除 override（用户意图优先）。
- **floating**：写入 `rule_class_overrides[window] = Floating`，从链移到 Floating Layer；用户 toggle 时清除。
- **space**：复用现有「平台移动 → `spaces_of_window` 读回确认 → 再提交引擎 membership」的路径（ADR-0013），**读回前不改引擎状态**。目标 Space 尚不是 Known Space 时，只在读回确认后 `ensure_space`（与现有 `moveContainerToSpace` 一致）。浮动窗口按浮动迁移；平铺窗口按平铺容器迁移。**新窗口先按既有分类进入当前 Space 的链或浮动层、取得容器身份，再迁移**；因此一次成功的 `space` 动作在源 Space 只会留下一个瞬态成员，不会留下半个容器。
- **slot**：在目标 Space 的 Window Chain 上按 1-based 序号 `insert_at`（越界夹到链尾），Slot Profile 为该槽位补默认比例（ADR-0017）。只有 tiling-eligible 窗口可应用。
- **follow**：移动确认后走 ADR-0033 的系统过渡切到目标 Space；默认关闭，因为每次新窗口都切 Space 会打断用户。
- **stand-in**：被规则移动的窗口如果正有 Snapshot Proxy，按 Stand-In Space Reconcile 销毁并在目标可见 Space 重建（ADR-0024）。

### 失败、重试与降级

| 情况 | 行为 |
| --- | --- |
| 目标 Space `id` 不存在 / `index` 越界 | 明确失败并诊断（不夹取、不猜一个近似的 Space）；窗口留在原地 |
| 窗口尚不可写（全屏、最小化、隐藏、AX 暂不可写） | `Deferred`，在窗口变为可写时重试；不强行退出全屏、不唤醒最小化窗口 |
| 移动已发出但 membership 未在读回窗口内确认 | `Pending`/`Deferred`，不提交引擎状态；有界重试 |
| 目标 Space 在另一块显示器且不可达 | 明确失败；不切换用户当前 Space（除非 `follow`） |
| 规则命中但窗口不满足动作前提（如 `slot` + 非 tiling-eligible） | 整条动作失败并诊断；不做「部分应用」 |
| 事实读不到 | 不记录 Decision，下一趟重试（ADR-0032/0034） |
| 超过有界重试 | `Failed` 终态；窗口留在原地；一条诊断；`spool rules undo` 可清理 |

原则：**规则失败绝不 park、绝不离屏隐藏、绝不覆盖用户刚完成的操作**。失败向前，留下诊断与恢复入口。

## 与现有机制的交互

- **多屏 Owner Display（ADR-0035、多屏 spec）**：规则不定义「窗口属于哪块屏」；它复用多屏 §1.3 的 Owner Display 推导（多屏 Q1、票 01）与窗口 live Space 归属（多屏票 02），跨屏移动的目标/插入/读回复用多屏 Q6、票 05。多屏 spec §2.4 已把「显式规则」排在「应用上次出现的显示器」与「macOS 实际落点」之前；本规则层就是那个显式规则，只决定**纳管后是否移动**，不改变归属推导，也不新增 `window → display` 事实。
- **Window Chain / Slot Profile（ADR-0017）**：`slot` 只改链顺序与目标槽位，不改 Slot Profile 的其它槽位；新槽位补默认比例。规则不重建链。
- **Known Spaces（ADR-0016）**：目标 Space 的完整状态由 `KnownSpaces` 拥有；跨 Space 移动在读回确认后创建/更新，不在移动前猜测。
- **Floating Layer（ADR-0004）**：`floating`/`ignore` 通过会话级 class override 表达，不新增第二个浮动列表；`space` 迁移浮动窗口时保持浮动身份。
- **Stand-in（ADR-0021/0024）**：规则移动引起的 Space 变化交给 Stand-In Space Reconcile 销毁/重建；规则不直接操作替身。
- **ADR-0032（新事实优先）**：规则是**意图**，不是事实。规则动作不能撤销用户之后的操作；跨 Loop 的 Pending 动作在提交前要确认窗口没有被用户移走（比对用户操作代次/当前实例），否则放弃。读失败不是「不匹配」。
- **ADR-0034（事实年龄）**：只用 current facts 求值；retained AX 事实只进诊断。非显示 Space 的窗口没有 current AX 事实，因此启动收编只能作用于可见窗口（Q7）。
- **ADR-0006（布局跳过）**：规则改变了链/层，会产生新的 Layout Effect；不匹配的窗口保持原 effect，可整趟跳过。
- **ADR-0013（读回后提交）**：跨 Space 动作必须走读回确认，失败不改引擎 membership。
- **ADR-0033（Space 过渡）**：`follow` 必须走系统过渡；不做私有 set 降级。
- **Window Class（`tiled`/`floating`/`ignored`）**：规则命中与否不改变分类器的既有判据；规则只是在其前面加一层显式 override。

## 安全阀、可观测性与恢复

- **全局 kill switch**：`windowRules.enabled = false` 时所有规则不裁决、不应用；配置仍是 all-or-nothing，写错整份回退默认。配置只在启动时读（现有模型），所以改开关需要重启 daemon；热重载是独立票（Q12）。
- **静态校验**：`match`/`action` 的未知字段、互斥字段、非法正则、空动作、重复 `name` 都在加载时拒绝整份配置；`spool config check` 输出带文件/行列与字段路径的错误。一个拼错的规则不会「静默不生效」。
- **诊断**：每次 Applied / Deferred / Failed 发一条诊断（subsystem `com.spool`，category `engine`），带规则序号与 `name`、窗口 id、动作、结果/失败原因；窗口标题等私有字段不进日志正文（沿用 GLOSSARY 的诊断约束）。
- **查看**：`spool rules list` 显示生效顺序与规范化后的 `match`/`action`（不需要 daemon，读同一份配置）；`spool rules explain <window-id>` 显示该窗口的 facts、命中的规则、Decision 与应用状态、最后错误（需要 daemon）；`spool status --windows` 的窗口条目增加 `rule`/`ruleApplication` 字段。
- **恢复**：`spool rules undo <window-id>` 把该窗口移回它所属显示器的可见 Space（Owner Display，见 ADR-0035）并清除其 Decision（需要 daemon）；即使 daemon 已重启、Decision 已丢失也能用。`spool rescue` 语义不变（只召回离屏停放的窗口，不会把另一个 Space 的窗口拉回来）。
- **默认无规则**：随包默认 `windowRules.rules = []`，`enabled = true`，`adoptExisting = false`。升级不会移动任何现有窗口；用户必须显式写规则。

## 用户故事

1. 作为一个用户，我想要新开的 Slack 窗口自动出现在我的沟通 Space，以便我不用每次手动拖过去。
2. 作为一个用户，我想要用 bundle id 写规则，以便应用改名或本地化后规则仍然有效。
3. 作为一个用户，我想要在不知道 bundle id 时用应用名写规则，以便快速开始。
4. 作为一个用户，我想要按窗口标题匹配，以便同一个应用里某个特定窗口去别处。
5. 作为一个用户，我想要把某个应用强制为浮动，以便它的面板不进入 Window Chain。
6. 作为一个用户，我想要某个应用完全不被 Spool 管理，以便我的特殊工具保持原样。
7. 作为一个用户，我想要用稳定的 Space id 指定目标，以便我增删/重排 Space 后规则不漂移。
8. 作为一个用户，我想要用「该显示器第 N 个 Space」指定目标，以便写起来像 `alt+2` 一样直观。
9. 作为一个用户，我想要指定新窗口插到第几个槽位，以便终端总是出现在链首或链尾。
10. 作为一个用户，我想要在一条规则里同时指定 Space 与 Slot，以便一次表达完整落点。
11. 作为一个用户，我想要规则按我写的顺序、首条命中生效，以便我能推理多个应用/标题规则的重叠。
12. 作为一个用户，我想要看到某个窗口命中了哪条规则，以便调试一条不生效的规则。
13. 作为一个用户，我想要规则里的拼写错误让 `config check` 带文件与行号失败，以便我不会带着半套规则运行。
14. 作为一个用户，我想要同一份配置能写成 JSON、TOML 或 YAML，以便使用我的编辑器与工具链。
15. 作为一个用户，我想要现有的 `init.lua` 继续工作，以便我不必迁移。
16. 作为一个用户，我想要 Lua 仍可用于算值与复用，但规则本身是纯数据，以便配置可移植、可校验。
17. 作为一个用户，我想要规则写错时整份配置回退默认而不是部分生效，以便行为可预测。
18. 作为一个用户，我想要没有规则命中的窗口行为与今天完全一致，以便规则是纯 opt-in。
19. 作为一个用户，我想要我手动移动/切换窗口后规则不再把它拉回去，以便窗口管理器不和我抢。
20. 作为一个用户，我想要规则到不了目标 Space 时窗口留在原地并留下诊断，以便窗口不会消失。
21. 作为一个用户，我想要一个全局开关关掉所有规则，以便我能快速恢复。
22. 作为一个用户，我想要 `spool rules explain` 与 `spool status --windows` 显示延迟/失败的裁决，以便我知道窗口为什么没动。
23. 作为一个用户，我想要 `spool rules undo` 把被规则移走的窗口带回可见 Space，以便从坏规则中恢复。
24. 作为一个用户，我想要规则默认不碰启动前就存在的窗口，以便升级不会重排我的桌面。
25. 作为一个用户，我想要显式选择「收编现有窗口」，以便把规则应用到当前会话。
26. 作为一个用户，我想要事实还读不到时规则先不裁决、稍后重试，以便一次 AX 抖动不会把窗口放错。
27. 作为一个用户，我想要标题规则只基于当前事实，以便不会用旧标题匹配错窗口。
28. 作为一个用户，我想要匹配「该应用的第一个窗口」，以便主窗口去目标 Space、之后的对话框走浮动。
29. 作为一个用户，我想要全屏/最小化窗口在变为可写前不被强行移动，以便规则不会退出我的全屏。
30. 作为一个用户，我想要在 `config effective` / `rules list` 里审计生效的规则，以便确认我改的配置真的被读入了。
31. 作为一个用户，我想要规则按窗口当前所在显示器解析序号，以便多显示器下「第 2 个 Space」说的是我看到的那块屏。
32. 作为一个用户，我想要 `follow` 默认关闭，以便新窗口不会突然把我的显示器切走。
33. 作为一个用户，我想要规则只作用于新窗口时行为可预测，以便我不担心打开一个应用就重排整个 Space。
34. 作为一个用户，我想要规则动作要么完整生效要么失败并诊断，以便没有「半个窗口在目标 Space、半个在原处」的状态。

## 实现决策

### 模块归属

- **`spool-domain`**：`WindowRule`、`RuleMatch`、`RuleAction`、`RuleFacts`、`RuleDecision`、`RuleSet` 与纯匹配函数；`rule_class_overrides` 的 per-window 语义（或作为 `KnownSpaces` 的会话级状态）。不读系统、不写窗口。
- **`spool-config`**：规范配置文档模型、格式前端（JSON/TOML/YAML/Lua）、唯一校验器、带位置的错误。产出 `LayoutConfig` + `RuleSet`，不接触引擎。
- **`spool-platform`**：新增按 pid 读 `bundleIdentifier` 的能力（`DesktopReading` 的只读 port），返回 `Result<Option<String>, ReadError>`；AX/CG/AppKit 类型只留在这里。该读取与多屏票 01/02 的 per-pid 应用事实读取共用同一缓存/代次（见「事实与新鲜度」），不新增第二个 `NSRunningApplication` 读取路径。
- **`spool-daemon`**：在 reconcile 管线中求值规则、维护 Decision 账本与应用状态、调用现有移动/分类路径、发诊断。规则动作跨 Loop 时受 Gate/ADR-0032 约束。
- **`spool-ipc` / `spool-cli`**：`rules list` / `rules explain <window-id>` / `rules undo <window-id>`；`spool status --windows` 增加规则字段；`config check/effective` 覆盖新格式。
- **`spool-testkit`**：scripted desktop 增加 bundle id 事实、可控的 membership 读回失败、按窗口的第一次出现时序。

### 配置与校验

- 规范文档是唯一契约；每种格式只负责产出 `ConfigValue`。
- 一个校验器；错误带 `file:line:col`（规范格式）或 `config.lua` + 字段路径（Lua）。
- 正则用 Rust `regex` crate（线性时间、无回溯）；加载时编译并缓存，非法模式整份回退。模式长度设上限（如 1024 字节）。
- TOML/YAML 需要新的工作区依赖；JSON 已有 `serde_json`。依赖版本在工作区统一 pin，新增前评估维护成本。
- 文件发现：单文件；多个候选时的优先级与诊断见 Q12。`spool config path` 打印实际选中的文件。
- 默认文件仍只有 `default.lua` 一份；不新增运行时默认。

### 规则语义

- 首条命中、动作原子、无字段合并。
- 每个窗口只裁决一次（会话内）；Decision 记录 Matched/NoMatch/Deferred/Applied/Failed。
- 规则求值在分类之前：先应用 `ignore`/`floating` override，再走既有分类；`space`/`slot` 在分类后应用。
- `slot` 1-based，越界夹到链尾；`space.index` 1-based，越界明确失败。
- `ignore`/`floating` 用会话级 class override；用户 toggle 清除 override。
- 用户操作优先：Decision 不重放；Pending 动作提交前检查窗口未被用户移走。
- 失败有界重试后终态，绝不 park/hide。

### 默认值

- `windowRules.enabled = true`、`adoptExisting = false`、`rules = []`。
- `follow = false`。
- 无内置规则（不替用户做决定）。

## 测试决策

**什么算好测试**：只测可观察行为——给定事实与规则，窗口最终属于哪个 Space/Slot/层、Decision 是什么、诊断说了什么；不测内部 map 的字段或匹配函数的调用次数。

**seam（尽量少、尽量高）**：

1. **纯匹配 seam（新增，最高价值）**：`RuleSet × RuleFacts → RuleDecision`。表驱动覆盖：单键/多键 AND、首条命中、无命中、正则、`firstWindowOfApp`、互斥动作校验。不读系统。
2. **配置归一 seam（复用现有 `spool-config` seam）**：`load_document(source, format) → ConfigValue` 与 `validate(ConfigValue) → LayoutConfig + RuleSet`。跨格式 parity：同一份文档用 JSON/TOML/YAML/Lua 写出，产出的 `LayoutConfig`/`RuleSet` 逐字段相等；错误位置可断言。
3. **daemon 集成 seam（复用 `EngineHost` + `spool-testkit` scripted desktop）**：写入含规则的配置 → 喂入窗口事实/Appeared 事实 → 驱动 loop → 断言 Space/Slot/层、Decision、诊断；覆盖用户覆盖、失败重试、事实不可读、stand-in 重建。
4. **平台 seam**：bundle id 读取走 fake `DesktopReading`；真实 NSRunningApplication 读取进 system probe / 真机 case。

**测试先例**：
- 配置跨格式/回退：现有 `spool-config` 的 `parse_source` 表驱动测试与 `load_from_source` 回退测试。
- 首见/链插入：`spool-domain` 的 `chain`/`known_spaces` 时序测试。
- daemon 行为：`engine_host/tests.rs` 的 scripted world + 诊断断言。
- 真机：`docs/agents/real-machine-regression.md` 的 `RM-*` 模式。

**建议新增的真机 case（实现票里登记，不在本票执行）**：

- `RM-RULES-001`：真实应用的新窗口按规则落到指定 Space/Slot；`desktop-disruptive`，profile `macos-27, accessibility, gui-session, multi-space`。
- `RM-RULES-002`：`ignore` 规则让真实窗口保持不受管；`agent-safe`/`desktop-disruptive`，profile `macos-27, accessibility, gui-session`。
- `RM-RULES-003`：非法规则（未知字段/非法正则/互斥动作）让整份配置回退默认并报错；`agent-safe`，profile `macos-27`。
- `RM-RULES-004`：`rules undo` 把被规则移走的窗口带回可见 Space；`desktop-disruptive`，profile `macos-27, accessibility, gui-session, multi-space`。
- `RM-RULES-005`：`adoptExisting` 与不可写窗口的延迟/恢复；`desktop-disruptive`，profile `macos-27, accessibility, gui-session, multi-space`。

**时序断言**（ADR-0032 要求）：测试必须覆盖「规则裁决 → 用户手动操作 → 后续 tick」与「事实先不可读 → 后变为可读」的先后，不只断言两个终态。

## 开放问题（待 owner 拍板）

一行版清单见 [open-questions.md](./open-questions.md)。每条给出选项与**我们的推荐默认**；owner 一句话确认或改选即可。裁决后把本 spec 转 `ready-for-agent`，票的 `needs-info` 同步解除。

| # | 问题 | 选项 | 推荐默认 |
| --- | --- | --- | --- |
| Q1 | 规则求值时机 | (a) 每个窗口只裁决一次，用户后续操作优先 (b) 每次 reconcile 重评，规则持续压过用户 | **(a)**。避免和用户抢窗口；也避免持续重写。 |
| Q2 | 多规则命中的优先级与合并 | (a) 有序列表、首条命中、动作原子 (b) 字段合并 (c) 额外 `priority` 字段 | **(a)**。最可预测、最好诊断；需要组合就写进同一条动作。 |
| Q3 | Space 目标与 `index` 解析基准 | (a) 同时支持 `id` 与 `index`；`index` 复用多屏的 Owner Display / 窗口归属（多屏 Q1、票 01/02；跨屏移动复用 Q6/票 05） (b) 只支持 `id` (c) `index` 按焦点显示器（与热键一致） | **(a)**。`id` 稳定，`index` 直观；显示器基准不另造，复用多屏推导。 |
| Q4 | Slot 序数与越界 | (a) 1-based，越界夹到链尾 (b) 0-based（与现有 `layout insert` 一致） (c) 越界报错 | **(a)**。用户配置面向人；另开票把 `layout insert` 对齐到 1-based 或明确文档化 0-based。 |
| Q5 | 标题匹配 | (a) `title` 精确 + `titleRegex` 正则（`regex` crate） (b) 只支持精确/包含 (c) glob | **(a)**。正则足够表达力，线性时间、无回溯；加载时编译、非法整份回退。 |
| Q6 | bundle id 来源 | (a) 新增按 pid 的 `bundleIdentifier` 只读事实 (b) 只匹配 `appName` | **(a)**。bundle id 是规则最稳的键；读取失败与「没有 bundle id」分开。 |
| Q7 | 启动时是否收编已存在窗口 | (a) 默认 `false`，`adoptExisting = true` 显式开启 (b) 默认 `true` | **(a)**。升级/重启不应重排桌面；非显示 Space 的窗口本来也没有 current AX 事实。 |
| Q8 | `follow`（移动后切显示器）默认 | (a) `false`，逐规则显式开启 (b) `true` | **(a)**。新窗口不应突然切走用户当前的显示器。 |
| Q9 | 失败重试与终态 | (a) 有界重试（例如 3 个 dirty tick / 5s），之后 `Failed` 终态并诊断 (b) 一次失败即放弃 (c) 无限重试 | **(a)**。覆盖「窗口还没可写/过渡未完成」的短抖，又不无限重写；失败向前。 |
| Q10 | `ignore` 语义 | (a) 完全不纳管；用户手动 toggle 可覆盖 (b) 仅不平铺，仍算浮动 | **(a)**。与 Window Class `Ignored` 一致；用户操作永远优先。 |
| Q11 | min/max 尺寸覆盖 | (a) 本期不做，schema 不接收 (b) 本期支持 per-rule `minSize`/`maxSize` | **(a)**。尺寸在首见时不稳定，且会与窗口三态/ADR-0002 交互；等真实需求再开票。 |
| Q12 | 配置文件发现与热重载 | (a) 单文件、按扩展名；多个候选时 `init.lua` > `config.toml` > `config.yaml` > `config.yml` > `config.json` 并打印诊断；热重载独立票 (b) 多候选报错 (c) 本期做热重载 | **(a)**。向后兼容、不丢配置；热重载依赖独立票。 |
| Q13 | 现有默认与 `1/3` 的迁移 | (a) 保留 `default.lua` 作为唯一随包默认，Lua 算术只是前端糖；规范文档用十进制 (b) 把默认迁成 TOML/JSON 并生成 Lua | **(a)**。避免双源；迁移成本低。 |
| Q14 | 恢复入口 | (a) 新增 `spool rules undo <window-id>`（回可见 Space、清 Decision） (b) 只靠 `spool rescue`/重启 | **(a)**。`rescue` 只召回离屏窗口，救不了被移到另一个 Space 的窗口。 |
| Q15 | `firstWindowOfApp` 定义 | (a) 该 pid 在本会话首个被观察到的窗口（被 Ignore 的也计数） (b) 该 pid 首个可布局且未被 Ignore 的窗口 (c) 匹配时该 pid 只有一个窗口 | **(a)**。确定、便宜、可解释；需要更细语义时用多条规则。 |
| Q16 | 全屏/最小化窗口是否可匹配 | (a) 可匹配；写几何/移动的动作延后到可写（不强制退出全屏/唤醒） (b) 直接不匹配 | **(a)**。`ignore`/`floating` 的判断仍需要匹配；移动类动作延后更安全。 |
| Q17 | 「跟随焦点 Space」作为动作目标 | (a) 本期不支持；只支持固定 `space` + `follow` (b) 支持 `space = "focused"`（把窗口送到当前焦点 Space） | **(a)**。语义容易和「用户正在看的 Space」漂移；先观察真实需求。 |

### 迁移代价（Q13 的参考）

把现有配置项映射进规范 schema 本身是 1:1 的（`spacePadding`、`containerPadding`、`loopHz`、`floatingMoveStep`、`offscreenCorner`、`snapshotRefreshIntervalMs`、`minContainerSize`、`windowCornerRadius`、`backdrop`、`standinControls`、`focusWrapping`、`ratioPresets`、`ratioStep`、`keys` 全部容纳）。实际代价在工具与依赖：

- 新增 TOML/YAML 解析依赖与 `regex` 依赖，需要工作区 pin 与供应链评估。
- `ratioPresets` 的 `1/3`、`2/3` 在规范格式里必须写成十进制（Lua 文件不用改）。
- Lua 后置校验没有表项行号，只能给 `config.lua` + 字段路径；规范格式有精确行列。
- 需要定义多个候选配置文件的发现规则与诊断；否则用户不知道哪份生效。
- `spool config show` 需要能把随包默认渲染成 JSON/TOML/YAML，否则非 Lua 用户没有起点。
- `spool config path/check/effective` 的输出与帮助文本要覆盖新格式与优先级。

## 不在范围内

- **热重载**：本 spec 不做；依赖独立的配置重载票。归一化设计使重载可以在未来替换不可变快照；重载后规则只影响新窗口，不重放已有 Decision。
- **自动迁移现有 `init.lua` 到 JSON/TOML/YAML**：不做。等价片段是文档；用户主动转换。
- **规则里的函数、闭包、条件表达式、循环**：不支持；Lua 只能作为作者糖产出纯数据。
- **`role`、窗口尺寸匹配、否定、OR 组合、`priority` 字段**：v1 不做（Q2/Q11）。
- **per-rule min/max 尺寸覆盖**：v1 不做（Q11）。
- **规则启动应用、执行脚本、发通知**：不做；动作只有 Space/Slot/Floating/Ignore。
- **跨显示器 ordinal 语义**：`index` 只在窗口所属显示器（或回退焦点显示器）内解析。
- **持久化 Rule Decision**：不跨 daemon 重启。
- **对非显示 Space 的窗口做启动收编**：没有 current AX 事实（ADR-0034），不做。
- **`spool rescue` 语义变更**：不变；恢复被规则移走的窗口用 `rules undo`。

## 补充说明

- **为什么首条命中而不是合并**：合并需要定义「Space 来自 A、Floating 来自 B」这类组合的优先级，还要处理互斥动作冲突；首条命中把复杂度交给用户可见的列表顺序，诊断也只报一个规则。
- **为什么规则只裁决一次**：ADR-0032 要求「用户操作结果不被后台回退」。持续重评会让规则在用户手动移动窗口后把它拉回，正是该 ADR 禁止的形态。裁决一次 + 用户覆盖清除 override，是同一原则在规则层的落地。
- **为什么不给默认规则**：默认规则会移动用户已有窗口；规则是 opt-in 的能力，随包默认必须是空列表。
- **与 i3/yabai 的差异**：i3 `for_window` 在窗口出现时执行命令，yabai 的 rules 是 ordered signals。Spool 采用「纯数据 + 首条命中 + 一次裁决」，因为 Spool 的 Space/Slot 模型是显式状态，跨 Space 移动必须走 membership 读回（ADR-0013），不能像 X11 那样直接改自己的树。
- **迁移代价清单（写进票 01/02 的验收）**：新增 TOML/YAML 与 `regex` 依赖；Lua 后置校验没有行号；`ratioPresets` 的 `1/3`/`2/3` 在规范格式里要写十进制；`default.lua` 保持为唯一默认；多个候选配置文件需要发现规则与诊断；`spool config` 子命令的输出要覆盖新格式。
- **与 ADR-0005 的关系**：ADR-0036 修订 ADR-0005。Lua 仍是受支持的作者前端与默认文件格式；沙箱、双预算、整份回退、`config` 子命令语义都不变。改变的是「运行时契约」：规范文档才是契约，Lua 只是产出它的一种方式。

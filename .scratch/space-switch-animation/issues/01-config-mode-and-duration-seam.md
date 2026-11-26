# 01: 过渡模式与时长走同一配置校验器，并传到平台 seam

Status: ready-for-agent
Blocked by: none
Requires: none

**用户可见结果：** 用户可以在 JSON / TOML / YAML / Lua 任一配置里写 `spaceSwitchAnimation = "system" | "stretch" | "instant"` 与 `spaceStretchDurationMs`（整数 0..=1000，默认 250），四种格式加载结果逐字段相同；写错枚举或时长会让 `spool config check` 报出字段路径与位置并整份回退到随包默认。`spool config effective` / `config show` 能看到新默认值 `system` / `250`。`switchSpace` 热键触发时，daemon 把选中的模式传给现有 `SpaceSwitching` 入口（本票只打通 seam：实际平台行为仍沿用当前非动画 swipe，由票 02/03 充实）。

**依据：** [spec](../spec.md#配置契约) 的「键设计」「校验与失败行为」两节；[ADR-0033](../../../docs/adr/0033-space-switch-goes-through-a-system-transition.md) 的三模式决策；[ADR-0036](../../../docs/adr/0036-config-normalizes-to-a-plain-data-document.md)；windows-rules [票 01](../../window-rules/issues/01-canonical-config-document-json.md) / [票 02](../../window-rules/issues/02-toml-yaml-frontends.md) 的未知字段、错误位置与整份回退约定。

## 要做的

1. 在 `spool-domain` 增加显式过渡模式枚举（建议 `SpaceSwitchAnimation`，`as_str()` 为 `system`/`stretch`/`instant`）与 `LayoutConfig` 的 `space_switch_animation`、`space_stretch_duration_ms` 字段；默认值单点定义在 `LayoutConfig::default()`：`system` / `250`。范围常量（0..=1000、默认 250）放 domain，不新增第二份运行时默认。
2. 扩展唯一的 `spool-config` 校验器：解析枚举（非法值报 `expected one of system, stretch, instant, found "<value>"`）、解析整数毫秒（越界报 `expected an integer from 0 through 1000, found <value>`；非整数沿用既有 `whole_number` 报错）；错误带 `file:line:col`（规范格式）/ `config.lua:<line>`（Lua）与字段路径；任一错误整份回退。
3. 在随包 `default.lua` 显式写出 `spaceSwitchAnimation = "system"` 与 `spaceStretchDurationMs = 250`，保持它是唯一运行时默认；不自动创建用户配置文件。
4. 把模式经现有 `SpaceSwitching::switch_space` 后面的私有 seam 传到平台：daemon 从 `LayoutConfig` 取模式并传给 `SystemDesktop`（可以先用明确的模式枚举替换今天的布尔 `animate`，但本票不改事件序列），fake `TestDesktop` 继续用 `space_switch_requests` 断言；不新增第二个 trait、RPC 或读回逻辑。
5. 更新 `config show` / `config effective` 的渲染，使四种格式都能显示两个新键；诊断文案遵循 unknown-field 既有约定：**顶层未知字段忽略**（拼错顶层键落回默认），配置文档/帮助里点明这一后果。
6. 不要夹取（clamp）越界值，不引入 `duration=0` 自动切模式的隐式语义；三种模式的实际可见动画由票 02/03 完成。

## 验收

- [ ] 同一份语义用 JSON / TOML / YAML / Lua 四种写法加载，产出的 `LayoutConfig`（含两个新字段）逐字段相等。
- [ ] 省略两个键时得到 `system` / `250`；`default.lua` 显式写出后结果不变。
- [ ] 非法枚举、非整数毫秒、`< 0`、`> 1000` 各一条：整份配置回退到随包默认，错误文本含字段路径与位置；不是只把出错字段换成默认值。
- [ ] 顶层未知字段仍被忽略（拼错的键落回 `system`）；不把顶层未知字段误判为错误。
- [ ] `spool config check` 对不存在的文件仍只读，不以任何方式创建/改写文件。
- [ ] fake `TestDesktop` 断言：缺省配置收到一次切换请求，显式 `instant` 也收到一次；daemon 引擎 Space/Focus 更新与今天一致。
- [ ] `cargo test -p spool-domain -p spool-config -p spool-daemon`、`cargo fmt --all` 通过。

## 测试范围

- `spool-config`：四格式 parity、默认值、四类非法值、整份回退、错误位置断言；沿用 windows-rules 票 01/02 的表驱动范式。
- `spool-domain`：枚举三值字符串往返、范围常量与默认值不漂移。
- `spool-daemon`：scripted `TestDesktop` 断言切换请求被发出；不测平台事件构造。

## 真机项

- 无。本票只做配置归一与 seam，平台可见行为由票 03/04 覆盖。

## 执行说明

- 从干净 worktree 另起实现分支；只改本票涉及的 crate，票内只跑相关 crate 测试；提交前运行 `./scripts/check`。
- 本票不写实现代码到 spec 分支，不跑真机。

## Answer

实现时票面「不改 SpaceSwitching trait 签名」与「把模式传到平台」互相矛盾：票 01 只传了 mode，`spaceStretchDurationMs` 的接线在票 02 完成（协调者批准沿既有 `switch_space` seam 追加 `duration_ms` 参数，不新增 trait/RPC）。票 02 交付 `4dc0a02b`。

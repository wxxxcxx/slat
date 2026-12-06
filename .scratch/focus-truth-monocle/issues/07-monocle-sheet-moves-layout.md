# 07: Monocle 目标规则第 2、3 支修正——可平铺浮窗也放大，非标准窗口先判后冻

**需要构建：** Monocle 开着时，焦点落到**可平铺的标准窗口**（例如被放到浮动层的标准窗口）时**把它放大**；焦点落到**非标准窗口**（系统打开/保存面板、sheet、对话框、菜单、tooltip）时**布局完全不动、不退出 Monocle**；关掉面板后仍停在原状态。

**阻塞于：** 无（票 05 已合入 main；ADR-0023 同日第二条 Amendment 与 GLOSSARY 已落）

**状态：** ready-for-agent

**依据：** ADR-0023 2026-12-06 第二条 Amendment（判定顺序 + 第 2 支改为放大）；owner 真机反馈（Item #150）

## 事实（已核实，不用重查）

- 现状判定顺序（`crates/spool-daemon/src/engine_host/maximize/monocle.rs:146-185`）：① 在 Window Chain → `Tiled`；② 在 Floating Layer → `Displaced`；③ `window_space` 属于别的 Space → `OtherSpace`；④ 其余按 `is_non_standard_window` 分 `NonStandard` / `Displaced`。
- **顺序 bug**：系统 Open/Save 面板是浮动的**非标准**窗口，第 ② 支先命中 → `Displaced` → `Restore`（还原旧目标），于是 Monocle 被临时退出——这正是 owner 看到的现象。
- 纯函数 `monocle_decision`（`crates/spool-domain/src/known_spaces/monocle.rs:50-77`）：`Displaced` → `Restore`。
- 放大本身已支持浮动窗口：`MaximizeState.layer`（`known_spaces/types.rs:97-106`）记录目标原来在平铺层还是浮动层。

## 验收标准

- [ ] 判定顺序改为「先分类，再分层」：先用既有标准窗口分类判非标准窗口 → `NonStandard`（冻结）；只有标准窗口才进入平铺 / 浮动 / 跨 Space 的分支
- [ ] 第 2 支改为放大：焦点是**可平铺的标准窗口**（浮动层或未受管）→ `Maximize(该窗口)`；纯函数里把这一支从 `Displaced/Restore` 拆出（例如 `FloatingStandard(WindowId)` → 放大）
- [ ] `Restore` 只保留给「没有可放大目标」的情形（例如焦点丢失/未受管且不可写）并保持「Monocle 不退出」
- [ ] 退出时按 `MaximizeState.layer` 把浮动目标放回浮动层（不能放回平铺链）
- [ ] 平铺 ↔ 浮动目标之间交接只写 A 与 B，其余窗口保持停放（沿用票 05 的交接 pass）
- [ ] 测试：非标准（sheet/Open-Save identifier/无标准子角色）→ 冻结且零写入；浮动标准窗口 → 放大；跨 Space → 冻结；平铺↔浮交接；退出回层
- [ ] 真机项登记为 `待人工验收`：Obsidian 菜单打开文件面板时布局不动；浮动标准窗口被放大；关面板后仍在 Monocle

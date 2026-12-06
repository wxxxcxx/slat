# 07: Monocle 开着时打开对话框，布局动了

**需要构建：** Monocle 开着时打开对话框 / 保存面板 / 系统 sheet，布局**完全不动**（不退出 Monocle、不还原、其他窗口不重排），关掉对话框后仍停在原状态。

**阻塞于：** 无（票 05 已合入 main）

**状态：** ready-for-agent

**依据：** ADR-0023 2026-12-06 Amendment 第 2 条（「非标准窗口（sheet、对话框、保存面板、菜单、tooltip）→ 目标不变，布局不抖」）；owner 真机反馈（Item #150，「4 sheet：开对话框时布局动了」）

## 现状（供定位，不是结论）

- 纯函数 `monocle_decision`（`crates/spool-domain/src/known_spaces/monocle.rs`）对 `NonStandard` 返回 `Keep`。
- 事实判定在 `crates/spool-daemon/src/engine_host/maximize/monocle.rs:146-185` `monocle_focus_fact`：先查**当前 Space 的 Window Chain**（`Tiled`）、再查 floating layer（`Displaced`）、再查 `window_space` 是否属于别的 Space（`OtherSpace`）、最后对未受管窗口用 `is_non_standard_window`（`crates/spool-domain/src/floating/classifier.rs:88-96`）分 `NonStandard` / `Displaced`。
- 分类器只看 `identifier`（Open/Save panel）与 `!live.is_standard_window()`。

## 排查方向（必须先定位，再改）

1. **对话框是否被当成「已受管」**：如果该 sheet/dialog 在 `Window Chain` 里（被 Spool 平铺过），第一分支 `Tiled` 直接命中 → `Maximize(sheet)`，布局必然动。这是最可能的原因。
2. **打开对话框是否让宿主窗口暂时从 AX 列表消失**：引擎把这些窗口驱逐/停放 → 幸存者重排；这与 Monocle 无关，是既有对账行为，需要区分。
3. **`live_window` 读失败** → `Unknown` → `Keep`（冻结），不会动布局；若真机动了，说明不是这条。
4. **打开对话框触发的 reconcile 是否带了 `PassOrigin` 动画入口**，导致「动一下再回来」。

## 验收标准

- [ ] 先出事实：用日志/探针证明「对话框打开那一刻，引擎做了哪一类决定（`Keep`/`Restore`/`Maximize`/驱逐）」以及它的输入事实（focus 窗口 id、是否在 Window Chain、subrole、identifier），写进 `/tmp/facts-150-sheet.md`
- [ ] 按事实修：若对话框被误判为 `Tiled`，判定必须先于 chain 检查区分非标准窗口；若属于宿主窗口被驱逐导致的既有重排，则本票改为「Monocle 期间冻结布局」并说明与既有对账的边界
- [ ] 回归测试：对话框（sheet 子角色 / 无标准子角色 / Open-Save panel identifier / 被受管但属非标准）在 Monocle 下都返回 `Keep`，布局写入集合为空
- [ ] 真机项登记为 `待人工验收`：Monocle 中开对话框布局不动、关掉后仍在 Monocle

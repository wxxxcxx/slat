# 01: 归属显示器只有一条推导规则

Type: preparatory

**切片说明：** 本票是 02–03 的显式前置票，只统一“Space 属于哪块屏”的推导 seam；它不单独宣称新的用户可见命令能力，后续可观测性与命令切片仍由 02、03 端到端交付。

Status: resolved

Blocked by: none

Requires: none

**需要构建：** 一个纯函数回答“这个 Space 的归属显示器是哪块”：正在显示它的屏；多块屏同时显示时取活动屏；都不显示时取显示器清单里第一块列出它的屏。呈现几何、`dump` 分组、恢复目标与 `focusDisplay` 目标解析都改用这一条规则，单屏行为逐项不变。本票按 spec Q1/Q2/Q13 的推荐默认实现；这些问题的答复若改变默认，本票随之修订。

- [x] 归属推导是 `spool-domain` 的纯值函数（显示器清单 + `SpaceId` → `Option<DisplayInfo>` 或其最小投影），不泄露 `CGRect`/`CGDirectDisplayID`。
- [x] 规则按 spec §1.3 实现：显示中优先 → 活动屏 → 清单首块；三档各有测试。
- [x] `presentation_owner_display` 的语义由该函数承担，不再有第二套“活动屏优先”的判断。
- [x] `dump` 的 Space 分组改用同一函数，删除 `display_space_owners` 的“首块获胜”扫描。
- [x] `restore` 的 `ScreenAreas::target_for` 用同一规则，后台 Space 仍恢复到拥有它的屏。
- [x] 双 fake 显示器的确定性测试：同一 Space 同时在两块屏的清单里时，四处读取点得到同一块屏。
- [x] 单显示器、无显示器、Space 不在任何清单里三种边界各有断言（含 `None` ≠ 空清单）。
- [ ] 既有 `cargo test --workspace` 与 `./scripts/check` 通过，单屏可见行为无变化。`待集成验证`

## Answer

**纯函数。** `crates/spool-domain/src/display.rs`：

```rust
pub fn owner_display<'a>(displays: &'a [DisplayInfo], space: SpaceId) -> Option<&'a DisplayInfo>;
pub fn owner_display_for_any<'a>(displays: &'a [DisplayInfo], spaces: &[SpaceId]) -> Option<&'a DisplayInfo>;
```

`owner_display` 是单 Space 入口，`owner_display_for_any` 把同一条三档规则套到窗口的 Space 清单（窗口没有自己的显示器事实，见 ADR-0035）。输入输出都是 domain 值（`DisplayInfo` / `SpaceId`），不含 `CGRect`、`CGDirectDisplayID`。`None` 只表示“没有任何清单列出它”，与 `spaces: Some(vec![])` / `spaces: None` 区分。

**读取点。** 四处（另加两处同规则重复）都改为调用它：

- 呈现几何：`presentation_owner_display` 删除，`spool-daemon` 的 `visible_spaces`、`target_display_in`、`present_current_interaction_impl` 改用 `owner_display`；`spool-platform` 的 `overlay_context` 用 `owner_display(...).filter(显示中)`，因为 overlay 是 Visible Space 路径（后台 Space 不建 overlay，单屏行为不变）。
- `dump`：`display_space_owners` 的“首块获胜”扫描删除，`dump_snapshot` 逐 Space 取 `owner_display` 归组；不在任何清单的已初始化 Space 仍回退活动屏。
- `restore`：`ScreenAreas` 直接持有 `Vec<DisplayInfo>`（`DisplayArea` 删除），`target_for` 调 `owner_display_for_any`。
- `focusDisplay`：`EngineHost::focus_display` 的“焦点窗口 Space 的屏”一档改用 `owner_display_for_any` + “必须正在显示该 Space”的过滤（后台 Space 不抢焦点）；`resolve_space_target` 的 `SpaceTarget::Id` 与 `tree_payload` 也改用同一函数。

`display_for_space`（只管第三档）随 `presentation_owner_display` 一并删除，避免留下第二套规则。

**改掉的旧测试。** 三个钉住旧语义的 `navigation::tests` 被替换：`presentation_owner_prefers_the_active_display_even_when_listed_later` 与 `presentation_owner_falls_back_to_the_first_current_display` 合并为 `display::tests::owner_display_takes_the_active_display_when_two_show_the_space`；`presentation_owner_ignores_a_display_that_only_lists_the_space` 钉的是“清单里有但没显示 ⇒ None”，与 §1.3 第三档相反，改为 `owner_display_falls_back_to_the_first_display_listing_a_background_space`。`exact_space_resolves_its_owning_display` 保留，断言从 `display_for_space` 换成 `owner_display`。

**新增证据。** `display::tests` 覆盖三档、单屏、无屏、不在清单、空清单、`owner_display_for_any`；`dump_groups_a_shared_space_under_the_display_that_owns_it`、`focus_display_uses_the_owner_rule_when_two_displays_show_the_same_space`（daemon）、`a_background_space_restores_onto_the_display_that_owns_it`（restore）用双 fake 显示器验证同一 Space 在四处读取点得到同一块屏。四个新测试都在“只保留第三档”的临时改动下失败，证明它们钉的是新规则。

**结果。** `cargo test -p spool-domain`（254）、`-p spool-daemon`（423）、`-p spool-platform`（239）全绿；`cargo check --workspace --all-targets` 通过；`cargo fmt --all` 已跑。本切片按派工要求未跑全量 `cargo test --workspace`、`./scripts/check`、真机与护栏，故最后一项保持未勾选。

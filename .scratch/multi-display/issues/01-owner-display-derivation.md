# 01: 归属显示器只有一条推导规则

Type: preparatory

**切片说明：** 本票是 02–03 的显式前置票，只统一“Space 属于哪块屏”的推导 seam；它不单独宣称新的用户可见命令能力，后续可观测性与命令切片仍由 02、03 端到端交付。

Status: ready-for-agent

Blocked by: none

Requires: none

**需要构建：** 一个纯函数回答“这个 Space 的归属显示器是哪块”：正在显示它的屏；多块屏同时显示时取活动屏；都不显示时取显示器清单里第一块列出它的屏。呈现几何、`dump` 分组、恢复目标与 `focusDisplay` 目标解析都改用这一条规则，单屏行为逐项不变。本票按 spec Q1/Q2/Q13 的推荐默认实现；这些问题的答复若改变默认，本票随之修订。

- [ ] 归属推导是 `spool-domain` 的纯值函数（显示器清单 + `SpaceId` → `Option<DisplayInfo>` 或其最小投影），不泄露 `CGRect`/`CGDirectDisplayID`。
- [ ] 规则按 spec §1.3 实现：显示中优先 → 活动屏 → 清单首块；三档各有测试。
- [ ] `presentation_owner_display` 的语义由该函数承担，不再有第二套“活动屏优先”的判断。
- [ ] `dump` 的 Space 分组改用同一函数，删除 `display_space_owners` 的“首块获胜”扫描。
- [ ] `restore` 的 `ScreenAreas::target_for` 用同一规则，后台 Space 仍恢复到拥有它的屏。
- [ ] 双 fake 显示器的确定性测试：同一 Space 同时在两块屏的清单里时，四处读取点得到同一块屏。
- [ ] 单显示器、无显示器、Space 不在任何清单里三种边界各有断言（含 `None` ≠ 空清单）。
- [ ] 既有 `cargo test --workspace` 与 `./scripts/check` 通过，单屏可见行为无变化。

## Answer

（实现后填写。）

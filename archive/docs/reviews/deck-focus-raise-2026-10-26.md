# Deck 焦点、置前与 presentation 身份修复

> **状态注记（2026-10-26）**：本记录中的 `Deck` 现称 **Column Tabs**，`DeckNext`/
> `DeckPrevious` 现为 `TabsNext`/`TabsPrevious`。正文保留当时用词，术语映射见
> [ADR 0026](../adr/0026-column-tabs-vs-native-tabs.md)。

基线：`4fea3aadc9855121e0c76703f8096821005a964d`

实现提交：`dde136f96dece00b43a9442e2aa957a0e745b841`

## 结果

普通显式 `window focus` 命中 `DeckOwned` 时不再直接降级为
`focus_without_raise`。焦点事务现在先提交对应的 Deck selection，再由 Deck
runtime 生成绑定 target、ownership、incarnation、selection revision 和
presentation generation 的一次性 permit，最后通过现有 `FocusWindow` 授权路径执行
`focus_with_raise`。内部 focus-only、automatic restore 和 `raise = false` 请求仍保持
零 raise。

Deck focus/raise 的完成条件现在包含 native order 证据。focus confirmed 只表示焦点
落地，不再清除 permit；系统通过 `window_order_in_session()` 检查目标是否位于所有与
其 frame 有正面积重叠的 `DeckOwned` 窗口之前。顺序不成立时，permit 最多保护一次
exact-target `SLSOrderWindow` 修复，并在下一次读回中重新验证。顺序不可读或修复后
仍不可验证时记录诊断并终止该 permit，不进行无限重试。

presentation 诊断现在同时给出 raw layout item 与 effective participant。member
包含真实 `window_id`、`visibility`、`focus_switch_eligible` 和
`effective_deck_participant`。当 minimized/hidden 成员被移出 strip 后，对应
remembered selection 也会被清理，且实际 `DeckOwned`/snapshot participant 不包含该
`window_id`。

## 设计取舍

- 没有放宽 `DeckRaisePermit`，而是把普通显式 focus 接入同一条 scoped grant 路径；
  stale ownership、incarnation、selection 或 generation 仍然在 native 写入前拒绝。
- 没有把 `AXRaise` 返回值或 focus confirmation 当作 z-order 成功。最终修复使用
  compositor-level `SLSOrderWindow`，因为 `AXRaise` 可能成功返回却只改变应用的
  key/main window。
- repair 是一次有界的同一 permit 内动作，而不是新的 focus retry；成功必须重新读取
  order，失败则 clear，避免隐藏的后台轮询。
- 仅修改 Deck runtime、focus admission、manager order adapter、inspection
  diagnostics 和相关测试；没有修改已合并的 per-column projection 或 width 行为。

## 回归覆盖

- 普通显式 focus 只对 exact Deck target 发出一次 `focus_with_raise`，非目标成员零
  raise；内部 focus-only 零 raise。
- ownership、presentation generation、incarnation、selection 任意 stale 时均不产生
  native focus/raise。
- focus confirmed 但 order stale 时 exact-target repair 恰好一次；order 已验证时不
  repair；order 尚未验证时 permit 保持，后续验证成功才清除。
- minimized 与 hidden 成员按 `window_id` 从 presentation participant、`DeckOwned`
  和有效 selection 中排除；visible member 的诊断字段可明确识别。

## 验证

- `cargo fmt --all -- --check`
- `cargo test -p spool -- command_dispatch::`（61 passed）
- `cargo test -p spool -- deck_runtime::tests`（44 passed）
- `cargo test -p spool -- stacking::`（21 passed）
- `cargo test -p spool`（1833 passed，2 ignored）
- `cargo test --workspace`（全部通过）
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo check -p spool --no-default-features --locked`
- `git diff --check`

本轮没有启动 daemon，也没有执行 merge、push 或 `cargo clean`。真机层面的最终
WindowServer 顺位观测仍需在合并后按既有 Deck 验收步骤确认。

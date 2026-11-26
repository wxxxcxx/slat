# `focus_wrapping` 默认 `off`，有意偏离 i3 上游的 `on`

i3 编译默认 `focus_wrapping yes`：方向聚焦走到最外层边界后跳回另一端。i3 之所以默认开，是为了让 `focus parent` 有意义 —— 从外层边缘按一下就能绕到对侧。

Spool 默认改为 `off`：到边即停。

## 考虑过的方案

- 照抄 i3 默认 `on`：被否决，"跳回另一端"在不使用 `focus parent` 的人看来是凭空跳跃，方向键的结果不再可预测。
- 移除回环能力：被否决，四档策略本身没有成本，且 i3 用户可能已经习惯。

## 后果

`on` / `force` / `workspace` 三档都保留，可通过 `~/.config/spool/config.toml` 的 `focusWrapping` 切回。同时也接受 i3 的布尔拼写（`yes`/`no`，或 `true`/`false`）。

这是本仓库唯一一处**有意**与上游默认值不同的地方。它与 `.scratch/focus-navigation/spec.md` §2 的记录一致，改动其中一方时必须同步另一方。

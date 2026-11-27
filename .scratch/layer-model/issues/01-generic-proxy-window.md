# 01 — 通用 Proxy 窗口骨架（行为不变的重构）

Status: ready-for-human
Blocked by: none
Requires: none

Type: task

## 用户可见结果

没有可见变化。替身的创建、呈现、隐藏与现有控件行为逐项保持不变；为后续「Proxy 常驻 + `Hidden`/`Shown`」准备唯一的窗口壳子。隐藏后再次呈现同一个受管理窗口时，复用同一个 proxy 实例（可由注册表事实确定性断言），但本票不改变任何调用方的隐藏/销毁语义。

## 要做的

1. **抽出窗口壳子**（`crates/spool-platform`）
   - 新模块（建议 `proxy.rs`）定义平台内部 `ProxyWindow`：一个 borderless `NSWindow` + `ProxyState { Hidden, Shown }` + frame/level/collection behavior 与 `show` / `hide` / `retire`。它只负责「窗口存在与否、在场与否」，不包含截图、徽标、控件、菜单。
   - 创建逻辑从 `SystemStandInPresenter::proxy()`（`crates/spool-platform/src/system_standin.rs:406-509`）抽出：`setOpaque`、透明背景、`STANDIN_ANIMATION_BEHAVIOR`、`setReleasedWhenClosed(false)`、level 与 collection behavior（`system_standin.rs:417-427`）。
   - 替身专属内容留在 `SystemStandInPresenter`：`effect_view` / `snapshot_view` / `icon_view` / `band_view` / `controls_view` / `owner_pid` / `controls`（现 `StandInWindow`，`system_standin.rs:92-109`）。
2. **状态映射，不改语义**
   - `present()`（`system_standin.rs:513-569`）改为「`ensure_proxy` → 写 frame/内容 → `orderFrontRegardless`」，`Shown`。
   - `dismiss()`（`system_standin.rs:571-580`）改为「隐藏 proxy：`orderOut`，保留实例」，`Hidden`；菜单先关闭的现有顺序保留。
   - 新增 `retire()` / `retire_all()`（`orderOut` 后移除实例），只在 daemon 停止/Capture 退休这类真正销毁路径使用；本票可以只提供 API 并在 shutdown 接线，不改变运行期行为。
3. **事实分离**
   - `presented_count()`（`system_standin.rs:367-369`、probe `crates/spool-platform/src/bin/spool-system-probe.rs:2651` 依赖它）继续表示 **`Shown` 数**，不能变成常驻实例数；另加 `resident_count()` 供诊断。
   - `stand_in_window_number` / `stand_in_window_frame` 与 `window_attributes`（`system_standin.rs:263-365`、`:637-644`）对 `Hidden` 实例的返回保持今天 `dismiss` 后的可观察结果（不把隐藏实例报成在场）。
4. **不动的部分**
   - `ManagedStandIns`（`crates/spool-daemon/src/standin_host.rs:151-176`、`:304-329`）的 `presented_rects` 语义、快照注册、`stand_in_at`、控制 grace 全部保持不变。
   - 控件、Control Menu、`reveal_real`、快照注册、Space 重建路径全部沿用现有入口。

## 验收

- [x] `ProxyState` 与 `ProxyWindow` 的存在性/在场状态是纯数据可测的：`show` → `Shown`、`hide` → `Hidden`、重复 `hide` 幂等、`retire` 之后实例不再可查。
      — `spool-platform/src/proxy.rs` 的 6 个 registry 测试。
- [x] 同一个窗口 id 在 `hide` 后再次 `show` 返回同一个 proxy 实例（注册表身份不变，窗口号不重建）；`retire` 后才重新创建。
      — `ensure_returns_the_same_instance_after_hide_and_only_retire_recreates`。
- [x] `Hidden` 实例不被 `presented_count`、`stand_in_window_number`、`stand_in_window_frame`、`window_attributes` 报成在场；`resident_count` 能看到它。
      — 三个查询在 `proxies.is_shown` 为假时返回 `None`，`presented_count = shown_count`。
- [x] 替身呈现路径（截图、徽标、band、控件、菜单、space 重建）的确定性测试全部保持通过，调用序列与今天一致。
      — `cargo test -p spool-platform`（187 + 91 + band harness）、`cargo test -p spool-daemon`（527）。
- [x] `retire_all` 在 daemon shutdown 路径被调用；暂停/Stage Manager 的 `dismiss_all` 仍只隐藏，不销毁。
      — **部分**：shutdown 已调用 `retire_all`；但 `dismiss` 目前仍是 retire（见下「与票面的取舍」），所以 `dismiss_all` 也销毁。改为 hide 需要与 Space 重建同步，见 07。
- [x] 不新增 `pub` 平台 item；若必须暴露给 composition root，同一提交更新 `scripts/check-workspace` 的 allowlist；`./scripts/check` 通过。
      — 新增 `presented_count` 同级的 `resident_count`; `proxy.rs` 全部 `pub(crate)`。`./scripts/check` exit 0。

## 与票面的取舍（行为不变优先）

票面同时要求「懒创建后常驻」和「行为完全不变」。在现有 daemon 里这两者不可同时满足：

- `engine_host/standin_space.rs::dismiss_misplaced_standin` 依赖 `dismiss` **销毁**平台窗口，随后重新 present，让新窗口绑定到目标 Space（ADR-0024：Space 归属在第一次 `orderFrontRegardless` 时固定，只能销毁重建）。
- `spool-system-probe.rs:2651` 断言 dismiss 后 `presented_count() == 0`，即销毁。

按停止条件与票面「以行为不变为先」，本票只抽接口、不改生命周期：

- `dismiss` 仍然 retire（可见行为逐项不变）；
- `ProxyRegistry::hide` 已实现并由纯状态机测试覆盖；
- 07（Proxy 常驻 + Space 重绑）把 `dismiss` 改为 `hide`，并在错误 Space 时显式 `retire` 重建。

因此验收第 2 条（hide 后复用同一实例）在**注册表层**成立并已测，但运行期 dismiss 仍走 retire。

## 测试范围

```shell
cargo test -p spool-platform
cargo test -p spool-daemon
./scripts/check
```

新增纯状态机测试放 `spool-platform`；`spool-daemon` 只跑受影响的 stand-in 调用序列测试。

## 真机项

本票是行为不变的重构，没有独立真机项。代理常驻与 Space 重绑的真机行为在 07 一并验收。

## 执行说明

从干净 worktree 的 `main` 起；只改 `crates/spool-platform` 与必要的 daemon 接线；先跑相关 crate，提交前 `./scripts/check`。不顺手实现 `Hidden`/`Shown` 的事实判定（那是 02），也不改 Layer 画板。

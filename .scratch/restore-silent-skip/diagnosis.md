# RM-RESTORE-001 `unrestored:0` 却停在停泊帧：诊断与修复

> 2026-11-26，分支 `wxxxcxx/restore-001`（base `6960673f`，main）。
> 结论：这是 **产品缺陷 (a)**——restore 没有搬窗口，却报 `unrestored: 0`。
> 探针的 CG 读回是真的，fixture 的基线也没错。

## 1. 现象与复现

```
quit left helper offscreen: Rect { origin: (1919,256), size: 600x600 }
```

daemon 日志同一时刻：

```
restore ran per application candidates:1 elapsed_ms:162 groups:1 max_parallel:8 unrestored:0
```

复现命令（桌面测试锁内，单独跑该 case）：

```shell
./scripts/build-system-probe
SPOOL_RUST_DAEMON_PATH=$PWD/target/debug/spool \
  ./scripts/desktop-test-lock \
  $PWD/target/debug/spool-system-probe --case RM-RESTORE-001 --json
```

修复前连续两次 FAIL，失败点固定为 `assert_restored_visible(.., "quit")`；
`probe_restore_visible_and_clamp`（探针进程内、顺序 `RestoreService`）却已经通过，
说明 fixture 本身可被还原，差异只在 daemon 侧。

## 2. 排除 (b) 与 (c)

**(b) 探针读到旧 AX frame / 读错窗口 — 排除。**
`assert_restored_visible` 调 `live_frame`，它先读 `FrameInventory`（`cg::enumerate_all`，
`OptionAll`）并直接返回 `window.cg_bounds`；只有 CG 缺 bounds 时才退回 AX。
即探针报告的就是 WindowServer 的 frame，也是产品自己判定落地（`window_landed` →
`window_server_frame`）的同一来源。daemon 的 CG 读也是停泊帧（见下 §3 的 `cg:` 字段）。

**(c) fixture 创建时就停在停泊帧，restore 忠实写回 — 排除。**
`probe_shutdown_restore_paths` 是先用 AX `park` 把窗口移到屏外、**再**启动 daemon。
restore 的目标不是「保存的 frame」，而是 `centered(RESTORE_SIZE=700x500, 目标显示器 visible frame)`
→ `(610,306,700,500)`。修复后真机读回正是 `frame:700x500 at 610,306`。

## 3. 根因（(a)）：缺 AX 事实被当成「应用拒绝移动」

在 `restore_window` 的决策点加一次性 `[DEBUG-r1]` 插桩（已删除），真机输出：

```
[DEBUG-r1] restore_window id:WindowId(203640) parked:false live:true facts:false
  title:None subrole:None titlebar:false movable:false resizable:false
  hidden:false min:false full:false frame:None
  cg:Some(Rect { origin: (1919,256), size: 600x600 })
```

即：

1. `plan` 从 WindowServer inventory 选中它（`managed` + `Normal` + CG bounds 屏外），
   所以 `candidates:1`。daemon 自己没 park 它（`parked:false`，是探针在启动 daemon 前 park 的）。
2. `fresh_live_window` 返回 `Some`，但快照里**完全没有这个窗口的 AX 事实**：
   `AXWindows` 只枚举当前显示的 Space 的**在屏**窗口，屏外窗口因此 `facts: None`。
   `accessibility::live_window` 把所有 AX 字段置为默认，其中
   `is_movable = facts.is_some_and(..) = false`。
3. `restore_window` 命中：

   ```rust
   Some(window) if !is_parked && !is_worth_restoring(window) => return false,
   ```

   `is_worth_restoring` 要求 `is_movable`，于是直接 `return false`——**不计入 unrestored**，
   也不写窗口、不产生任何诊断。`place` 从未被调用，所以日志里既没有 `window write refused`
   也没有 `window did not come back on screen`，`quit` 干净退出。

这与 `4c5de3a0` 修过的「静默丢失」是同一类，但那次只覆盖了 `live == None`
（`None if is_parked => {}`）；`live == Some` 且 AX 事实缺失的路径仍然把
**缺失事实**读成**应用选择**。ADR-0032 第 3 条明确禁止把一次被跳过的写上报告成成功。

`[DEBUG-r1]` 已按前缀清除，仓库内无残留。

## 4. 修法

`crates/spool-domain/src/restore.rs` 的 `is_worth_restoring`：

```rust
!window.is_minimized
    && !window.is_full_screen
    && !window.is_hidden
    // `is_movable` 是 `facts.is_some_and(..)`：读不到 AX 事实就等于 false。
    // 那是事实缺失，不是应用拒绝移动；把它当拒绝会跳过写入并上报
    // `unrestored: 0`（ADR-0032：被跳过的写入不是成功）。
    && (window.is_movable || !window.has_accessibility_facts())
```

`LiveWindow::has_accessibility_facts()` 本来就存在，文档写明的语义正是
「adapter 的 `facts: None` 是缺失事实，不是窗口自报默认值」。
可读 AX 元素仍报 `is_movable == false` 的窗口继续留给应用（不写入）。

修复后真机：

```
shutdown_restore=quit   window:203686 frame:700x500 at 610,306
shutdown_restore=signal window:203687 frame:700x500 at 610,306
quit_signal_restore=quitRpc,signal exactly_once
graceful_restore_boundary=minimized left_alone
graceful_restore_boundary=hidden left_alone
system_probe=passed
```

写窗口走的是 `write_frame` 的 fallback：普通 `place` 因 `AXWindows` 不含该窗口返回
`WindowNotFound`，再走 `place_off_space` 的有界远程 token 定位并成功落地。

## 5. 确定性回归测试

`crates/spool-daemon/src/engine_host/tests.rs`（先红后绿）：

- `graceful_restore_restores_a_managed_offscreen_window_without_ax_facts`
  —— 未 park、CG 屏外、AX 事实全缺的 managed 窗口必须被写回可见区，
  并断言走的是 off-space locator（`off_space_writes == vec![id]`）。
  修复前：窗口停在 `(2000,100)`，断言红。
- `graceful_restore_counts_a_managed_offscreen_window_whose_write_does_not_land`
  —— 同样场景但写入不落地，必须返回 `unrestored == 1` 且产生
  `window did not come back on screen` Error。修复前返回 0，断言红。

测试 fake 的 `ax_facts_missing` 现在完整模拟 adapter 的 `facts: None`
（标题/subrole/titlebar/movable/resizable/frame 全部缺失），不再只清 frame 与 movable。

## 6. RM-RESTORE-001 的判定标准

- **PASS**：两个 daemon 各记录一次 `shutdown_restore_started/completed/stopped`；
  quit 与 signal 后，探针以 **WindowServer（CG）frame** 读回屏外 helper 落在 visible area，
  居中目标为 700x500（第三窗被系统 clamp 到 550 高）。最小化与隐藏窗口不被移动。
- **FAIL**：daemon 报 `unrestored: 0` 而 CG 读回仍在停泊帧。
  这不接受「AX 会滞后」作为解释——判据只认 CG。
- **BLOCKED**：无 accessibility/skylight 权限、外部 Spool daemon 占用桌面、fixture 无法 park。

## 7. 本轮其它观察（不在本票范围）

- RM-RESTORE-001 前置的 launch registration 偶发
  `launch registration did not report existing windows as appeared: missing [...]`，
  重跑即过；与 restore 无关（失败发生在 case 之前）。
- `RM-WRITE-001` 偶发 `AX attribute AXWindows timed out`，重跑即过。

## 8. 收尾验证暴露的回归：最小化窗口被移动（49760c23 引入，已修）

在 `49760c23` 上跑 `real-machine-regression run --suite core` 时，RM-RESTORE-001 在
`probe_restore_skip_boundaries` 的最小化边界失败：

```
minimized helper was treated as unrestored or moved:
before=(1919,256) 600x600  after=(610,306) 700x550  count=0
```

`must_leave_alone` 依赖 `is_minimized`，而它同样来自快照里的 AX 事实。最小化窗口不在
`AXWindows` 的「在屏」子集里，快照于是 `facts: None`、`is_minimized=false`；
§4 的修复让它从「被静默跳过」变成「被写入」，于是被搬到居中恢复帧。
（此前该边界只是**碰巧**通过：旧代码把同一缺失读成 `is_movable=false` 而跳过。）

修法：`restore_window` 先用 `restore_live_window` 取事实——快照没有 AX 事实时，
用 `WindowReading::live_window_read_now` 按窗口身份直读该应用（绕过快照代次，
ADR-0032 的 Live Fact）。直读失败才退回快照形状，仍然尝试写入并计真实失败。

确定性测试：`graceful_restore_leaves_a_minimized_window_the_snapshot_cannot_describe`
（fake 的 `ax_facts_missing` + `is_minimized=true` 同时模拟「快照读不到 / 应用说自己最小化」），
先红（`writes` 3 vs 2）后绿。


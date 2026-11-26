# Slot Drag 重启后拖不动 — 诊断、修复与明早验收

日期：2026-11-24（夜间诊断，2026-11-23 23:5x 起）
分支：`wxxxcxx/slot-handle-round2`（基线 `0cbe57b7`）

## 结论（先说结果）

1. **确定缺陷（已修）**：Slot Drag 的遮挡清单（`windows_front_to_back`）通过共享 AX 快照读取。
   窗口写入和 Space 事件会持续让该快照进入 `invalidated`，而一次全量 AX 抓取在本机
   **超过 750ms**，`ensure_window_snapshot()` 的有界等待（750ms）等不到新一代 generation。
   结果：按下把手确实进入 handler，但死在 `slot drag window inventory unreadable`，
   Slot Drag 永远 arming 不了。
2. **overlay 命中链路本身没坏（已实测证明）**：把手是一个真实的 Spool `NSPanel`，
   `CGWindowListCopyWindowInfo` 显示它 `layer=3`、`24x18`、位置与引擎计算的 handle rect
   像素级一致、且 z 序最前；`AXUIElementCopyElementAtPosition` 在蓝条中心返回
   `pid=spool / role=AXWindow / subrole=AXSystemDialog`。
3. **重启后“按下到不了 handler”的最可能机制（已加固）**：Spool 是后台 accessory app。
   把手 panel 的 content 是 `FirstMouseInteractionView`（`acceptsFirstMouse:` 返回 YES），
   但可见的蓝色 pill 是一个**覆盖整个 content 的普通 `NSView` 子视图**（默认返回 NO）。
   后台 app 的首次点击由 hit view 决定是否接受 → 命中 pill → 被拒 → 不进 handler；
   同时该子视图也让 content 的 cursor rect 失效。已把 pill 改成 `CALayer`（不参与 hit-test），
   并在 interaction view 上实现 `cursorUpdate:` / `mouseEntered:` 让 hover 有反馈。
   > 这一条需要**一次真人点击**最终确认（见文末验收）。
4. **hover 无反馈是独立的展示缺陷（已修）**：后台 app 的 cursor rect 不生效；
   daemon 用全局 mouse-moved 调 `NSCursor.set()` 又会被前台 app 覆盖。
5. 用户看到的白框是 `FocusBackdropPresentationSpec`（白、1pt、默认 `BelowNormal(1)`），
   不是 Slot Drag 的 Source 轮廓（白、3pt、`Floating`）。日志里从没有过 source/target
   feedback 的 present，说明拖动从未 armed。

## 日志与代码证据

### inventory 超时（确定）

旧 daemon（18:39 启动的构建）在 23:11:50–23:12:33 共 6 次按下，每次都有：

```
"message":"slot drag window inventory unreadable"
"fields":{"reason":"AX window snapshot was invalidated is unavailable"}
```

全程共 14 条（`grep -c`）。这条日志只在 `begin_slot_drag_at` 已经
`origin == Local` 且 `handle_handle_rect.contains(point)` 之后才会打印，
所以旧构建上「按下确实命中把手、进入了 slot drag 分支」。

- `crates/spool-platform/src/window_snapshot.rs:134` `valid_snapshot()`：
  `completed_invalidation < latest_invalidation` 时返回
  `Unavailable("AX window snapshot was invalidated")`。
- `crates/spool-platform/src/window_snapshot.rs:12` `INITIAL_SNAPSHOT_WAIT = 750ms`；
  `:324` `ensure_ready()` 只在 750ms 内等一代「未被 invalidated」的 generation。
- 本机一次全量抓取 >750ms 的直接证据：`spool status` 稳定 0.82s 返回，且每次都是
  `(Window list unavailable: AX window snapshot is warming is unavailable)`——
  CLI 进程自己新建的 cache 在 750ms 内没有 publish 出任何 generation。
- 写窗口本身会 `invalidate()`（`system_window_writer.rs:54`），AX observer 的每次
  `AXWindowMoved/AXWindowResized` 也会 `invalidate_if_initialized()`
  （`system_observation.rs:182`），所以按下时刻几乎总是 invalidated。

### overlay / 指针源（排除项）

实测（daemon pid 15108 / 诊断构建，均未锁屏时）：

- `CGWindowList`：`layer=3 win=182822 bounds=1039,391 24x18 onscreen=true`，z 序除菜单栏外最前。
  引擎同一时刻算出的 handle rect 是 `1039.64,390.95,24x18`。
- `AXUIElementCopyElementAtPosition(1051,400)` → `pid=15108 role=AXWindow subrole=AXSystemDialog`。
- 诊断构建（`SPOOL_DEBUG_POINTER=1`）：global + local monitor 都安装成功；
  合成 move/down/drag/up 全部到达 daemon（origin 分别为 Local/Global）；
  在蓝条中心 `1051,400` 合成 down 得到 `origin=Local`。

结论：事件源与 overlay 都存在且工作。真实按下没有进入 handler，只能是**点击没有落在
那个 24x18 的 panel 上**（第一次点击被 first-mouse 语义吞掉，或指针差了几个点），
而 24x18 极小、又没有 hover 反馈，人无法确认自己是否对准。

### 关于“expectedFrame 高 1889”的旧线索（不是根因）

`expectedFrame=1469,955,740,1889` 里的 `1469,955` = 屏幕 `1470x956` 各减 1，
是 `calculate_offscreen_rect` 的 `BottomRight` 停车位
（`crates/spool-domain/src/layout.rs:221`）。窗口因为槽位小于最小尺寸而被 park，
不是布局比例/坐标翻转错误。`layout reset` 也无法消除它（5 个窗口在这块屏幕上本来就
满足不了各自最小尺寸）。它与本 bug 无关。

## 修复

1. `crates/spool-domain/src/ports.rs:166` 新增 `WindowReading::window_rects`
   （默认退回 `windows(on_screen_any_window)`，不影响 fake/testkit）。
2. `crates/spool-platform/src/system_desktop.rs:148` 实现 `window_rects`：
   直接 `cg::enumerate_all()`（WindowServer 扫描），完全不依赖 AX generation。
3. `crates/spool-daemon/src/engine_host/interaction.rs:361`
   `slot_drag_windows_front_to_back` 改用 `window_rects`；只有在适配器仍失败时
   才退回一次 ensure/retry。
4. `crates/spool-platform/src/system_interaction.rs`：把 split handle 与 slot handle 的
   装饰 pill 从 `NSView` 子视图改为 `CALayer` 子层（不再抢占 hit-test /
   `acceptsFirstMouse:`）；`FirstMouseInteractionView` 新增
   `cursorUpdate:` / `mouseEntered:`（后台 app 的 hover 光标）。
5. 新增 debug seam `SPOOL_DEBUG_POINTER`（`debug_seam.rs`）：打开后结构化日志会记录
   `pointer_event`（monitor 层）、`pointer engine event`（进入 handler 层）、
   `pointer slot drag stage`（origin/space/handle/inventory 哪一步拒绝）、
   `pointer slot drag inventory`、`pointer slot drag release`（current/target）。

## 确定性测试

- 新增 `engine_host::tests::a_slot_drag_handle_press_reads_windowserver_bounds_without_waiting_for_ax`：
  AX inventory 永久 invalidated、WindowServer bounds 可读时，按下把手仍然 arm，
  且 `snapshot_ensures == 0`（不再等 AX generation）。
- 既有 `slot_drag_does_not_arm_when_occlusion_inventory_is_unreadable` 仍然通过：
  两种 inventory 都读不到时依旧拒绝 arming（产品语义未变）。
- `cargo test -p spool-daemon` → 269 passed；`cargo test -p spool-platform` → 61+16 passed；
  `cargo test -p spool-domain` → 188 passed。

## 明早验收步骤（owner）

修复在 daemon 侧，**需要重新构建并重启 daemon**：

```shell
./scripts/build
.build/product/spool quit        # 这只停 App-owned / 本机 daemon
SPOOL_DEBUG_POINTER=1 .build/product/spool run > /tmp/spool-run.log 2>&1 &
```

1. 切到有 5 个窗口的那个 Space（`spool tree --json` 里 tree 非 null 的 Space 1）。
2. **悬停**蓝色把手：现在应出现张开手掌光标（新行为，确认你已对准）。
3. 在蓝条中心按下并按住：应出现 Source 白色轮廓，**窗口本身不应移动**。
4. 拖到另一个槽位：其他槽位出现 accent 轮廓；松手应完成 swap（焦点跟随内容）。
5. 若仍失败，把这几类日志发我即可定位到具体一步：
   ```shell
   grep -E 'pointer engine event|pointer slot drag stage|slot drag window inventory' /tmp/spool-daemon.log | tail -20
   ```
   - 只有 `pointer_event`、没有 `pointer engine event`：事件在 monitor→engine 之间丢了。
   - `pointer engine event` 有 but `stage=origin-not-local`：点击落在了真实窗口而不是 panel。
   - `stage=outside-handle`：没对准蓝条（现在 hover 光标可以提前发现）。
   - `stage=inventory-unreadable`：bounds inventory 也读不到（权限/锁屏）。

注意：diagnose 期间机器在 00:12 左右锁屏，锁屏会让 AX 读取失败、窗口被 park/stand-in。
解锁并重启 daemon 后会自动重新接管；这不是本 bug 的一部分。

## 当前机器状态（2026-11-24 00:2x）

- 屏幕在 00:12 左右自动锁屏（`loginwindow` layer 2000/2004 覆盖全屏），无法继续真机点击。
- 我启动的诊断 daemon 已 `spool quit`，**现在没有 daemon 在跑**；明早解锁后按上面
  “明早验收步骤”重新构建并启动即可（先解锁、再启动，避免锁屏期间的 AX 失败把窗口判成 floating）。
- 我临时使用的窗口采样器/点击器都在 `/tmp/spool-observe/`，不属于仓库，可随时删。
- 提交：`811855dd fix(daemon): arm Slot Drag from a WindowServer bounds inventory`。

## 残留风险 / 待人工验收

- **待人工验收**：真机点击把手完成 swap（RM-INPUT-002）。确定性测试无法覆盖
  AppKit 的 first-mouse 与真实点击。
- Slot Drag Handle 仍是**单个窗口**（split handles / backdrop 都是按 Space 存的）。
  带 `can_join_all_spaces=false` 的窗口会绑定到创建时的 Space；目前只在有 tree 的
  Space 上呈现，所以本 bug 没被它触发，但多 Space 场景值得单独开 ticket。
- `cancel_all_pointer_interactions()`（ApplicationTerminated / ApplicationHidden）
  会清掉把手但不重放，直到下一次 `present_focus_backdrop()`；诊断中观察到过
  “backdrop 还在、把手已消失”的窗口期。建议后续 ticket：它应只取消手势，不应隐藏 UI。
- 锁屏/睡眠会让 AX 读取失败（`AXError(-25201)`），daemon 会把窗口判为 floating；
  这是环境行为，解锁后恢复。

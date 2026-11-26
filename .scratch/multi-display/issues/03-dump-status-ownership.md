# 03: `dump` / `status` 说清每个窗口属于哪块屏的哪个 Space

Status: resolved

Blocked by: 01（归属显示器只有一条推导规则）

Requires: none

**需要构建：** 用户不读代码也能回答“这个窗口属于哪块屏的哪个 Space，为什么”。`dump` 的层级保持显示器 → Space → 窗口，但分组、`current` 与 Space 种类都使用同一份归属事实；`status` 给出屏级摘要与当前焦点显示器。本票按 spec Q1 的推荐默认实现；答复改变默认时随之修订。

- [x] `dump` 的 Space 分组使用 spec §1.3 的唯一归属规则，与呈现几何一致。
- [x] 每个 `DumpSpace` 标出它是不是所属屏的当前 Space，并标出种类（普通桌面 / 全屏应用 / 其他），全屏 Space 一眼可辨。
- [x] 每个 `DumpWindow` 的 `space_id` 与它所在 Known Space 一致；live Space 归属不可读时输出 `null` 而不是猜测。
- [x] `status` 每块屏列出 `DisplayID`、frame、是否活动、Space 数量、当前 Space；并单独列出当前焦点显示器。
- [x] 焦点显示器不可读时明确写“不可读”，不回退成主屏冒充。
- [x] 单屏与双 fake 显示器各有快照测试；JSON 与人类可读输出都断言同一组事实。
- [x] `dump` 仍然只读缓存事实，不触发 AX 读或布局写。

## Answer

**归属事实只有一个入口，并带出“为什么”。** `crates/spool-domain/src/display.rs` 新增 `owner_display_with_rule` / `owner_display_for_any_with_rule`，返回 `OwnedDisplay { display, rule }`；原有 `owner_display` / `owner_display_for_any` 成为同一函数的薄投影（`OwnerRule`：`Showing` / `ActiveShowing` / `ListedOnly`）。`dump` 不再自己推导分组，每个 Space 与每个窗口都从这次调用得到 `display_id` 和 `owner_rule`。

**dump（`spool dump [--json]`）。** 层级仍是显示器 → Space → 窗口；`DumpDisplay.spaces` 按归属屏分组，归属未知的 Known Space 进入顶层 `unowned_spaces`，不再回退到活动屏。

| JSON 字段 | 文本 | 含义 |
| --- | --- | --- |
| `displays_readable` | `(display inventory unavailable)` | 显示器清单读取失败；`false` 时 `displays` 为空不代表机器没有屏 |
| `displays[].spaces_readable` | `(Space inventory unavailable)` | 该屏的 Space 清单不可读；空 `spaces` 表示未知，不是“没有 Space” |
| `displays[].spaces[].current` | `current=yes/no` | 归属屏**正在显示**这个 Space（原 `current` 从引擎当前 Space 改为这条 live 事实） |
| `displays[].spaces[].engine_current` | `engine_current=yes/no` | 引擎自己的当前 Space；与 `current` 分开以暴露两者的滞后 |
| `displays[].spaces[].display_id` | `display=<id>` / `display=-` | 归属屏；`unowned_spaces` 中为 `null` |
| `displays[].spaces[].kind` | `kind=desktop/fullscreen/other/unknown` | `user_desktop` / `fullscreen_app` / `other`；清单不列该 Space 时为 `null`/`unknown` |
| `displays[].spaces[].owner_rule` | `owner=showing/active-showing/listed-only/unknown` | 命中 §1.3 哪一档 |
| `unowned_spaces` | `Unowned Spaces (no display lists them)` | 没有屏列出的 Known Space；窗口仍在其下展示 |
| `windows[].space_id` | `space=#N` | 窗口所在的 Known Space（即包含它的 `spaces[].windows` 的父 Space） |
| `windows[].display_id` | `display=<id>` / `display=-` | 由 `space_id` 的归属屏推出；Space 无主时为 `null` |
| `windows[].owner_rule` | `owner=...` | 同上，窗口自己的归属档位 |
| `windows[].live_spaces` | `live=[..]` / `live=[]` / `live=unknown` | live Space 归属；`null`/`unknown` 表示读不到，空数组是“可读且没有 Space” |

文本示例（单屏，确定性 fixture）：

```text
Dump (schema spool-rpc-v1)
Display main "Main"  frame=0,0 1920x1080  active=yes  main=yes
  Space #1   display=main current=yes engine_current=yes kind=desktop owner=showing
    0         tiling    -        #4      Terminal  shell 4  layout=0,25 960x1055    real=0,25 960x1055      parked=no       yes
      pid=4242  onscreen=yes  facts=-  visible=yes  space=#1  display=main  owner=showing  live=[1]  standin-real=-  parked-at=-  slot-profile=[0.62]  ignored=-
    floating  floating  -        #9      Preview   picture  layout=100,100 640x480  real=100,100 640x480    parked=no       no
      pid=5151  onscreen=yes  facts=-  visible=yes  space=#1  display=main  owner=showing  live=[1]  standin-real=-  parked-at=-  slot-profile=[0.62]  ignored=-
```

双 fake 屏（左屏显示 #1 并列出全屏 #3，右屏显示 #2，#9 无主）：

```text
Dump (schema spool-rpc-v1)
Display left "Left"  frame=0,0 1000x1080  active=yes  main=yes
  Space #1   display=left current=yes engine_current=yes kind=desktop owner=showing
    ...
  Space #3   display=left current=no engine_current=no kind=fullscreen owner=listed-only
    ...
      pid=4242  onscreen=yes  facts=-  visible=yes  space=#3  display=left  owner=listed-only  live=unknown  standin-real=-  parked-at=-  slot-profile=[0.62]  ignored=-
Display right "Right"  frame=1000,0 1200x1080  active=no  main=no
  Space #2   display=right current=yes engine_current=yes kind=desktop owner=showing
    ...
Unowned Spaces (no display lists them)
  Space #9   display=- current=no engine_current=no kind=unknown owner=unknown
    ...
      pid=5151  onscreen=yes  facts=-  visible=yes  space=#9  display=-  owner=unknown  live=[]  standin-real=-  parked-at=-  slot-profile=[0.62]  ignored=-
```

**status。** 每块屏的行保留原有 `DisplayID` / frame / active，`Spaces` 行新增数量；末尾新增焦点行：

```text
Displays and Spaces:
  - Built-in Display active [main-display] 1440x900 at (0, 0)
    Spaces (2): [7, 8] | Current: #7
  Focus Display: unavailable (daemon is not running)
```

双 fake 屏示例：

```text
Displays and Spaces:
  - Left active [left] 1000x800 at (0, 0)
    Spaces (1): [1] | Current: #1
  - Right [right] 1000x800 at (0, 0)
    Spaces (2): [2, 3] | Current: #2
  Focus Display: Right [right]
```

`status` 的 daemon payload 新增 `focusDisplayID`（字符串或 `null`），由 `EngineHost::current_focus_display_id` 按 §3.5 的焦点链解析；daemon 未运行、查询失败或未给出该字段时分别写 `unavailable (daemon is not running)` / `unavailable (status query failed)` / `unavailable (daemon reported no focus display)`，不拿主屏或活动屏冒充。

**测试。** 新增/更新：

- `spool-domain::display::tests::owner_rule_reports_which_tier_named_the_display`：三档归属分别返回 `Showing` / `ActiveShowing` / `ListedOnly`，无屏返回 `None`。
- `spool-daemon::engine_host::tests::dump_reports_two_display_ownership_current_kind_and_live_space`：双 fake 屏的分组、逐屏 `current`/`engine_current`、全屏 `kind`、`owner_rule` 与窗口的 `display_id`/`live_spaces`。
- `dump_reports_a_known_space_no_display_lists_as_unowned`、`dump_says_the_display_inventory_is_unreadable`、`dump_marks_a_display_with_an_unreadable_space_inventory`：无主/不可读都是明确输出，不静默省略。
- `dump_reports_unknown_visibility_when_space_membership_is_unreadable` 增加 `live_spaces == None` 断言。
- `spool-cli::dump::tests::dual_display_json_and_text_agree_on_grouping_current_kind_and_owner`：同一 fixture 的 JSON 与文本断言同一组事实；`unreadable_inventories_are_stated_instead_of_looking_empty` 覆盖空清单与不可读清单的措辞。
- `spool-cli::status::tests::status_summarizes_each_fake_display_and_names_the_focus_display`、`status_reports_the_daemon_focus_display_without_guessing`：双 fake 屏摘要与焦点显示器的可用/不可用措辞。
- `dump_snapshot_groups_tiling_and_floating_windows_without_live_reads` 继续断言 `dump` 不触发 live AX 读或写。

**结果。** `cargo test -p spool-domain -p spool-ipc -p spool-cli -p spool-daemon` 全绿（257 / 16 / 24 / 427），`cargo fmt --all` 已跑。按派工要求未跑全量 `cargo test --workspace`、真机与 `./scripts/check`；本票 `Requires: none`，双屏结论均为确定性 fake 证据，真机归属仍由 `RM-DISPLAY-*` 覆盖。

## Comments

- 2026-11-26: CLI 入口已合并为 `spool status --windows`（`--json` 与 `--windows` 组合时布局快照在 `windows` 键下）。RPC 方法 `dump` 保留给系统探针与 real-machine regression；本票正文的历史命令拼写不改。

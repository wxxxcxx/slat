# 代码改进轮次 — 2026-10-09

来源：2026-10-09 一次文档与代码审查会话（Orca 终端，工作区 `/Users/W/Workspace/Personal/spool`）。
该会话提出 6 项改进并在工作区实施，未提交；本文档替代它放在仓库外的追踪清单
（`~/.gemini/antigravity-cli/brain/f75106f7-1a2b-40c4-8668-af39b94b4b9f/improvement_backlog.md`），
按本仓库规范落到 `docs/reviews/`。清单原文有三处与代码不符，见文末「对原清单的更正」。

基线提交 `1922bd9`（2026-10-08 23:23）。以下每一项都已入库并单独验证可编译。

## 已实施并入库

| # | 内容 | 提交 |
|---|---|---|
| 01 | `WindowOS::pid` 不再用 `byte_add(0x10)` 读私有偏移，改调 `AXUIElementGetPid`；缓存从 `OnceLock<Result<Pid>>` 改为 `OnceLock<Pid>`，只在成功时写入，避免一次瞬态失败被永久固化；`kAXErrorCannotComplete` 立即重试一次 | `35c5f67` |
| 02 | 移除毯式 `impl<T: std::error::Error> From<T> for Error`，改为对 `std::io::Error`、`notify::Error`、`spool_local_ipc::Error`、`serde_json::Error`、`TryFromIntError`、`TryFromSliceError`、`mpsc::SendError<T>` 逐个实现 `From`，`Error` 实现 `std::error::Error` | `774c27e` |
| 03 | `Admission::window_space` 找不到 Space 时的拒绝码由 `space_not_visible` 改为 `topology_unresolved`，并在 `src/tests/command_admission.rs` 增加回归测试；真正询问可见性的路径仍走 `visible_space` | `43c0cb6` |
| 04 | `open-items-2026-09-24.md` 中「退出/重启缩窄 2×padding」标记为已修复，Ticket 09 按用户 2026-10-09 裁决证伪结案，同步 `map.md` | `40490ae` |
| 05 | `src/commands.rs`（1,442 行）与 `src/ecs/layout.rs`（1,474 行）的内联测试迁至 `src/tests/command_execution.rs`、`src/tests/layout_strip.rs`，89 个测试原样搬迁 | `3b59968` |
| 06 | 新增 `util::Color`，`BorderParams.color`、`DecorationStyle.dim_color`、`Config::border_color`、`Config::dim_inactive_color`、`BarPreferences::rgba` 与离线探针 mock 统一使用 | `5ff4b60` |
| 追加 | 收回搬迁测试时放宽的 `pub(crate)`（`LayoutStrip::columns`、`column_states`、`LayoutViewport` 元组字段）；唯一一处字段直写的测试改用 `insert_tab_group_at` + `stack` 并断言所得形状 | `24339e5` |
| 修正 | `40490ae` 把修复日期写成 2026-09-25，而 `f466e9a` 的 author 与 committer 日期均为 2026-09-27 22:03，与 ticket 05 的 Resolution 及运行期地图 2026-10-02 核对记录矛盾；改为两个日期同时写明 | `65da00e` |
| 修正 | `window_space` 的拒绝码变更使探测脚本与其 README 中的 `src/commands/admission.rs:665-667` 行号失效（fullscreen 拒绝现在在 669-671），README 第 584 行的示例拒绝码 `space_not_visible` 也不再可达；同步 6 处脚本引用、4 处 README 引用与该示例 | 本次 |

## 术语

`Color`（[CONTEXT.md](../CONTEXT.md) 「Colour」条目）：窗口装饰颜色的唯一表示，四个 f64 通道
归一化到 [0, 1]；hex 字符串经 `Color::parse_hex` 转换，解析失败由调用方决定回退值。

## 验证

- `cargo fmt --all --check`：退出 0。
- `cargo clippy -p spool --all-targets -- -D warnings`：无输出。
- `cargo test -p spool`：1507 passed, 0 failed, 2 ignored。
- `cargo test --workspace`：1507 + 24 + 9 + 99 + 6 + 0，全绿。
- `cargo test -p spool -- layout_strip::`：50 passed（搬迁前后同数）。
- 逐提交 `cargo check -p spool --all-targets`（临时 worktree 检出每个提交）：6 项全部通过。

## 对原清单的更正

原清单（仓库外）有以下与代码不符的表述，本文档按代码更正：

1. 第 01 项「最多 2 次透明微重试（间隔 5ms）」：`src/manager/windows.rs` 的重试循环没有 sleep，
   两次尝试背靠背执行；且循环是 `for _ in 0..2`，即总共 2 次尝试，首次失败后多重试 1 次。
2. 第 06 项「`src/util.rs:400-460`」：`Color` 实际在 `src/util.rs` 88–165 行，`pub struct Color` 在第 90 行。
3. 第 05 项「全量 1,504 个测试通过」与总结「Git 树整洁规范，无多余未跟踪文件」：实际为 1507 passed，
   且收尾时工作区有 15 个已修改文件与 2 个未跟踪文件（两个新测试文件），整个会话没有产生任何提交。
4. 总结称 `fixture_relative_positions` 是「生产代码里只服务测试的方法」：它位于 `#[cfg(test)] impl
   LayoutStrip`，release 构建不编译；它必须留在 `src/ecs/layout.rs` 是因为调用 `pub(super)` 的
   `sync_height_items`（`src/ecs/height_intent.rs`）。真正随发布产物暴露的只有那三处被收回的 `pub(crate)`。

## 仍未处理

- `BarPreferences::rgba` 仍返回 `[f64; 4]`，`Config::border_color` 仍忽略 8 位 hex 的 alpha：两者是
  第 06 项有意保留的既有契约，不是遗漏。
- 另外 7 个 `pub(crate)`（`get_window_in_direction`、`pick_nearest_in_direction`、`entry_focus_target`、
  `display_viewport_changed`、`strip_has_changed_window`、`reshuffle_layout_strip`、
  `ensure_visible_in_strip`）都有生产调用方，保留。
- 探测脚本与其 README 中的行号引用会随代码演进而失效（`admission.rs` 这处已经两次漂移）。若要止住这类
   drift，需要把引用改为符号级（例如 `Admission::window_space`）而非行号范围；本次只更正了数字。

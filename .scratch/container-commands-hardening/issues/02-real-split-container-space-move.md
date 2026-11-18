# 02: 真实迁移 Tiling split 子树到另一个 Space

**需要构建：** 两个窗口组成的 Tiling split 通过真实 daemon 一次性移动到目标 Space，再整体恢复，证明多窗口 Batch 在私有平台 bridge 上成立。

Blocked by: 01 — 隔离 WindowServer bridge 并保留精确移动结果

Evidence: .scratch/container-commands-hardening/evidence.json
Requires: macos-27, accessibility, active_multi_space, window_space_write

Status: resolved

- [x] 真实 probe 聚焦 split 根容器并只发送一次 `moveContainerToSpace`。
- [x] 两个叶子窗口的 membership 都进入目标 Space，并从源 Space 移除。
- [x] 目标树接纳完整子树且不 Retile；源树焦点按 spec 回退。
- [x] 默认 `follow=false` 时 daemon 仍停留在源 Space。
- [x] helper 恢复后两侧 membership 和树结构正确。
- [x] Ticket 05 的 Answer 记录当前 run ID 与证据边界。

## Answer

TDD 按红→绿推进三次：先证明 EngineHost 当前没有记录/提交两窗口平台 batch，再补齐测试夹具并断言 `move_windows_to_space` 只收到一次 `[WindowId(1), WindowId(2)] -> target Space`；随后用 desktop-I/O-disabled case 复现 move 后错误接纳无关窗口，并在 `sync_visible_spaces` 入口增加 gate；最后先让 split JSON 校验测试因缺少 snapshot seam 变红，再实现只接受“split 根 + 两个 leaf”且能逐字段证明子树未 Retile 的解析器。

实现把 `RM-SPACE-002` 从直接调用 `SystemDesktop` 的单窗口探针改为真实 daemon 闭环：

- `RM-SPACE-002` 专用 AppKit helper 报告用于源 split 的两个窗口和一个目标树 anchor；probe 先通过真实 bridge 把 anchor 的 membership 放到目标 Space，临时真实 daemon 再通过 debug probe seed seam 建立“源 split + 非空目标 leaf”。probe 用 `focus parent` 聚焦源 split 根容器，再省略 `follow` 发送一次 `moveContainerToSpace`。
- 读回两个 split 窗口都进入目标 Space 且不包含源 Space；目标既存 leaf 的 ContainerID/WindowID 保持不变，新 50/50 父 split 的 incoming child 与移动前 split 根的 ContainerID、orientation、ratio、children 和 focus 标志逐字段相同，证明插入而非 Retile。完整根移除后源 Space 无树、daemon `focusedWindowID = none` 且 active Space 仍是源 Space。
- 恢复时先 `switchSpace` 到目标，再用第二个 `moveContainerToSpace` 将同一 split 整体移回；随后切回源 Space，验证两侧 membership、source split 树和 target 原 leaf。daemon 日志在 forward 后必须只有一条 `moveContainerToSpace` received，最终必须恰好两条（forward + restore）。
- 失败路径始终尝试通过真实 bridge 将两个 helper 窗口移回源 Space；daemon 使用一次 `.quit` RPC 收尾，超时才 kill 本 probe 拉起的临时子进程。

提交前确定性验证：

- `cargo test -p spool-daemon moving_a_split_`：PASS，4 tests，覆盖双窗口单 batch、desktop-I/O gate、完整根源焦点回退及非空目标树 50/50 插入不 Retile。
- `cargo test -p spool-platform --bin spool-system-probe`：PASS，8 tests，覆盖 split snapshot、Retile 拒绝、target leaf/incoming split 保真、daemon JSON log request 计数及合并后的 display probe tests。
- `cargo test --workspace`：PASS。
- `swift test --package-path .`：PASS，12 tests / 3 suites。
- `./scripts/check`：PASS。
- `./scripts/test-fast`：PASS。
- `./scripts/build`：PASS，产物位于 `.build/product/`。

集成后发现 deep preflight 的 daemon 路径注入缺口：`feature-preflight` 直接启动 system probe，却未设置新版 `RM-SPACE-002` 必需的 `SPOOL_RUST_DAEMON_PATH`。先增加 `scripts/test-feature-preflight.py` 回归测试复现该遗漏，再抽出 `scripts/system_probe_paths.py`，让 `feature-preflight` 与 `real-machine-regression` 共用 `scripts/build-system-probe`、`target/debug/spool-system-probe`、`target/debug/spool` 及同一 probe environment。`scripts/check` 现在执行该回归测试，防止 deep 路径再次漏掉环境变量。preflight 首轮还暴露 daemon log 的 request 计数错误读取 top-level 而非 `fields.method`，已用 Rust 单测先红后绿修复。

真机验证：

- `./scripts/feature-preflight --deep --json`：PASS；`accessibility`、`screen_capture`、`multi_display`、`active_multi_space`、`display_move_targets`、`window_space_write` 全部 PASS，`blocked = []`。
- `./scripts/real-machine-regression run --case RM-SPACE-002 --json`：PASS，run ID `20261118T151141-55126`，duration `11.667s`。
- Probe 证据：`split_container_space_move=passed windows:150318,150319 anchor:150320 container:t:4294967298 source:1 target:1397 follow:false source_focus:none target_insert:noRetile requests:forward=1,total=2`；run cleanup check 为 `no orphaned helpers or temporary bundles`。

最终双轴复审无高/中问题，本票关闭为 `resolved`。真机证据边界是该机器上的 macOS 27.0.1、双显示器、各 2 个普通 Space；cross-display follow 由 Ticket 03 的独立证据覆盖，本票不重复主张。

最终 manifest 快照：runtime code commit `06bfd33a617e3a4fc9ac53ac2a12163679da84f4`；`RM-SPACE-002` run `20261118T151141-55126` duration `11.667s`、window IDs `150318,150319`；`RM-DISPLAY-003` run `20261118T151154-55192` duration `15.312s`、window IDs `150340`；full core suite run `20261118T151323-55528` 为 16/16 PASS（core 内 Space `150599,150600` / `11.138s`，Display `150638` / `15.158s`）。

- Profile：`macos-27` PASS；`accessibility` PASS；`active_multi_space` PASS；`window_space_write` PASS。

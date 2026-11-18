# 07: Split handle 拖动与指针保持 1:1

**需要构建：** 拖动 split handle 时，窗口边界的移动距离与鼠标移动距离一致，不再因为容器尺寸不同而放大或缩小。

Evidence: .scratch/split-handle-bounds/evidence.json
Requires: macos-27, accessibility, skylight

Status: resolved

- [x] ratio delta 使用实际 split parent 的宽/高换算，不使用固定 1000/800 常量。
- [x] 水平与垂直拖动都有非基准尺寸回归测试。
- [x] 真实系统探针或人工拖动确认鼠标与边界位移一致。
- [x] `cargo test --workspace`、`swift test` 与相关 system probe 通过。

## Answer

根因有两部分：

1. split handle 的 `NSTrackingArea` 创建时是 `1×1`，overlay window 后来 resize 到 `48×4`/`4×48` 时没有同步更新，实际可交互区域仍然极小。
2. drag ratio 使用固定 `1000pt`/`800pt`，而不是实际 split parent 尺寸；1920pt 宽屏幕上因此产生约 1.9 倍位移放大。

修复：

- 每次放置 handle 后用 content bounds 重建 tracking area；system probe 现在断言 tracking rect 必须等于 content bounds。
- ratio delta 改为 `pointer delta / parent_rect.width` 或 `height`，水平与垂直方向均有非基准尺寸单测。
- debug probe seed 路径启动 pointer monitors，使真实鼠标拖动可以走生产 interaction 路径。

验证：

- `cargo test -p spool-domain overlay::tests`：PASS，含 `horizontal_drag_delta_uses_the_actual_parent_width` 与 `vertical_drag_delta_uses_the_actual_parent_height`。
- `cargo test --workspace`：PASS。
- `swift test --package-path .`：PASS，12 tests / 3 suites。
- `SPOOL_RUST_DAEMON_PATH=target/debug/spool target/debug/spool-system-probe --case RM-INPUT-001 --json`：PASS。
- 真实拖动：鼠标水平移动 200pt，左侧窗口宽度从 942pt 变为 1141pt，误差 1pt。
- Tracking area：system probe 观察到 2 个可见 handle，tracking rect 与 content bounds 一致。

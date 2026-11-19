# 05: Pointer Interaction 与 system probe 收口

Status: ready-for-agent

Blocked by: 04 - Reconcile、Startup 与 Restore 使用只读 projection

Requires: none

**需要构建：** Drag to Swap、split handle、Drop Zone、Overlay 与 system probe 使用 KnownSpaces 的只读 Tree 与 Layout Memory projection；ratio 调整和 leaf swap 通过 KnownSpaces 行为操作完成，不再直接读写 `WindowModel` 的内部状态。

- [ ] pointer interaction 可从当前 Known Space 的只读 projection 取得 Tree、Layout Memory、Window Interaction Rect 和 ContainerID。
- [ ] split handle 的 ratio 调整通过 KnownSpaces 行为操作完成。
- [ ] Drag to Swap 的 leaf-window swap 通过 KnownSpaces 行为操作完成。
- [ ] Focus、Floating、Stand-in、Overlay 与焦点气泡行为保持不变。
- [ ] system probe 通过公开 projection 验证 Tree、窗口身份、Drop Zone 与切换后的 Space 状态。
- [ ] `RM-INPUT-001` 与 deterministic interaction 场景继续通过，不因 KnownSpaces 迁移改变鼠标事件、Gate 或 Layout Memory 语义。


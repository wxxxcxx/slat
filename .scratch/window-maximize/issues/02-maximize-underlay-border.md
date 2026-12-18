Status: ready-for-agent
Blocked by: 01
Requires: window-maximize
Evidence: .scratch/window-maximize/evidence-02.json

# 02 - Prominent Underlay Maximized Border & Final Verification

## 目标

强化最大化状态下 Underlay 位于最大化窗口与 `visibleFrame` 之间 padding 环区的边框视觉（显眼高亮描边 + 柔和发光，token 归属 `spool-domain::presentation` 并预留后续流光动画扩展点），双向登记真机项 `RM-WINDOW-MAXIMIZE-001`，完成全量 7 条确定性门禁验证。

## 范围

1. **领域视觉 Token（`spool-domain::presentation`）**：
   - 检视并增强 Underlay 最大化边框呈现规格（更显眼的强调色、边框厚度/内边距贴合 padding 环区、柔和外/内发光参数，命名与结构预留后续流光环动画升级边界）。
2. **平台层 Underlay 渲染（`spool-platform::underlay`）**：
   - 按新 token 渲染最大化态 Underlay 醒目边框，确保最大化进入即显、退出/关闭即隐藏，且不影响鼠标点击与窗口交互。
3. **文档、双向真机登记与全量门禁**：
   - 更新 `docs/agents/command-flow.md` 与 `README.md`（将 `⌥⏎` 描述同步为单窗口最大化）。
   - 在 `docs/agents/real-machine-regression.md` 与 `scripts/real-machine-regression` 双向登记 `RM-WINDOW-MAXIMIZE-001`（标 `待人工验收` 且未勾选）。
   - 落盘 `.scratch/window-maximize/evidence-02.json`。
   - 跑通全部 7 条确定性门禁命令：`cargo test --workspace`、`swift test --package-path .`、`./scripts/check`、`./scripts/test-fast`、`./scripts/test-contract`、`./scripts/test-e2e`、`./scripts/build`。

## 验收标准

- [ ] Underlay 最大化边框 token 归属领域层、渲染醒目清晰，进出最大化生命周期完全同步。
- [ ] 全量 7 条确定性门禁命令全绿，真机项 `RM-WINDOW-MAXIMIZE-001` 双向登记完成。

# 06: 迁移测试、删除旧 facade 并完成回归

Status: ready-for-agent

Blocked by: 01 - KnownSpaces 保存完整 per-Space 状态; 02 - Engine 命令路径写入 KnownSpaces; 03 - 跨 Space Container 操作与身份定位; 04 - Reconcile、Startup 与 Restore 使用只读 projection; 05 - Pointer Interaction 与 system probe 收口

Requires: macos-27, accessibility, input-monitoring, screen-recording

Evidence: .scratch/known-spaces-deepening/evidence.json

**需要构建：** 所有测试迁移到 KnownSpaces 的行为 seam 和明确 test-only fixture，确认没有 production 调用者后删除 `WindowModel`、`model()`、`model_mut()` 以及活动状态镜像实现。最终仓库只保留 KnownSpaces 一个 production 写入口，并完成确定性、system 与 real-machine 回归。

- [ ] 测试通过 KnownSpaces 行为 interface 构造场景并观察 outcome/只读 projection；不得直接设置 production root、focused node 或 Layout Memory。
- [ ] 保留一个明确隔离的 test-only fixture seam 用于导入完整 Known Space 世界。
- [ ] 扩张期行为对照测试转为 KnownSpaces 终态测试，不保留对旧 facade 内部字段的重复断言。
- [ ] 删除 `WindowModel`、`model()`、`model_mut()`、活动 Space Tree/Floating/Focus 镜像和所有旧写入口。
- [ ] 全仓库不存在绕过 KnownSpaces 修改 per-Space 状态的 production 路径。
- [ ] Focus、Floating、Space 切换、跨 Space move、Manual Reconcile、Restore、Drag to Swap 与 split handle 的用户可见行为不回归。
- [ ] 运行 `cargo test --workspace`、`swift test --package-path .`、`./scripts/check`、`./scripts/test-fast`、`./scripts/test-contract`、`./scripts/test-e2e`、`./scripts/test-system` 与 `./scripts/build`。
- [ ] 运行相关 core real-machine suite 并保存 evidence；缺少 profile 时记录 BLOCKED，不写成 PASS。

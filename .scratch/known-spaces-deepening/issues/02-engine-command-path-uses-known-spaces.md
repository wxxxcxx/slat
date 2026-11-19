# 02: Engine 命令路径写入 KnownSpaces

Status: ready-for-agent

Blocked by: 01 - KnownSpaces 保存完整 per-Space 状态

Requires: none

**需要构建：** `EngineState` 继续作为用户命令入口，但 Focus、Floating、Layout、Swap、Toggle 等命令全部通过 KnownSpaces 的行为操作执行。单 Space 内的命令不再经过 `model_mut()` 或可变 Tree/Focus 旁路，现有命令 outcome 与用户可见行为保持不变。

- [ ] `EngineState` 不持有第二套 Tree、Floating、Focus 或 Layout Memory 真相。
- [ ] Focus、Tiling/Floating 切换、方向 swap、window/container swap 与 orientation 命令通过 KnownSpaces 行为操作完成。
- [ ] 命令 outcome 保留现有 `changed`、swap rejection、layout status 与焦点结果语义。
- [ ] 需要 active Known Space 的命令在没有 active Space 时返回明确结果，不隐式创建 Space。
- [ ] 旧 facade 只能作为适配层供尚未迁移的调用者使用，不能成为 EngineState 命令路径的写入口。
- [ ] 行为测试通过 EngineCommand 与只读 projection 验证结果，不直接设置内部 root、focused node 或 Layout Memory。


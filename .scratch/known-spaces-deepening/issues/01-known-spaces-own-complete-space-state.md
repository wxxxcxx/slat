# 01: KnownSpaces 保存完整 per-Space 状态

Status: ready-for-agent

Blocked by: none

Requires: none

**需要构建：** 引入 `KnownSpaces` 与 `KnownSpaceState`，让每个 Known Space 完整拥有自己的 Container Tree、Floating Layer、Focus Owner、`user_floating` 与 Layout Memory。显式创建和切换 Known Space 后，这五类状态必须完整保存与恢复；旧 facade 可以暂时作为兼容 adapter，但不得继续拥有第二份状态真相。

- [ ] `KnownSpaces` 使用单一 canonical 表示保存 `current_space` 与全部 `KnownSpaceState`。
- [ ] 每个 `KnownSpaceState` 持有 Tree、Floating Layer、Focus Owner、`user_floating` 与 Layout Memory。
- [ ] 活动 Space 不再额外复制 Tree、Floating Layer 或 Focus。
- [ ] 只有显式 `ensure_space` 行为可以创建 Known Space；查询、切换和普通成员操作不得静默创建空树。
- [ ] 允许没有 active Space；需要 active Space 的操作返回明确 outcome 或不执行。
- [ ] 切换 Space 不 clone/take/put 状态，完整恢复 Tree、比例、Floating 顺序/MRU、Focus、`user_floating` 与 Layout Memory。
- [ ] Focus Owner 失效时由 KnownSpaces 内部按 Tree 与 Floating Layer 恢复，调用方不再手工同步 focus。
- [ ] 旧 facade 在扩张期委托给 KnownSpaces，行为保持兼容且不形成第二份可变状态。
- [ ] 测试只通过 KnownSpaces 的公开行为 interface 建立、切换并观察两个 Known Space 的完整状态。


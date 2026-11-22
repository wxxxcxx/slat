# 03: 显示器迁移收窄为平铺容器

**需要构建：** `moveContainerToDisplay` 的方向与精确 DisplayID 路径只迁移当前焦点中的平铺容器；浮窗焦点得到明确的 `requiresTilingContainer`，且不产生任何状态或系统写入。旧的浮窗跨显示器相对位置路径被删除，`RM-DISPLAY-003` 改为证明平铺迁移，`RM-DISPLAY-004` 证明浮窗拒绝。

Blocked by: 01 — Floating Move 像素命令与安全几何; 02 — 按 Focus Domain 分派 alt+shift+hjkl

Requires: macos-27, accessibility

Status: ready-for-agent

- [ ] domain outcome 新增 `requiresTilingContainer`；方向与精确 DisplayID 两条 `moveContainerToDisplay` 路径都以当前 Focus Domain 判定目标。
- [ ] Floating Focus 返回 `requiresTilingContainer`，不复用 `unsupported`、`noFocusedContainer` 或 silent no-op。
- [ ] 浮窗拒绝时不读取或写入浮窗 frame、不调用 Space 迁移、不切换 Space，并保持 Space membership、frame、Focus Owner、Window Chain、Slot Profile 与 follow 状态不变。
- [ ] 删除浮窗显示器间 frame 转移、相对位置保持、不可读浮窗 geometry 失败路径，以及仅供该分支使用的 `movedGeometryFailed`。
- [ ] 平铺容器的方向目标、精确 DisplayID、follow 与恢复路径保持既有行为；`alt+shift+[` / `alt+shift+]` 等浮窗跨 Space 能力不被误删。
- [ ] 原“浮窗跨屏保留相对位置”成功测试替换为浮窗拒绝且零副作用测试；原“浮窗 frame 不可读阻止跨屏迁移”测试删除，并在同一提交更新覆盖账本。
- [ ] `RM-DISPLAY-003` probe 与 runbook 改为平铺容器 fixture，覆盖方向和精确 DisplayID 的 target/follow/restore；独立 `RM-DISPLAY-004` 覆盖浮窗焦点拒绝。
- [ ] command-flow、CLI help、真实机器 runbook 与当前测试契约同步；历史 `.scratch/container-commands` 文档不追改。
- [ ] hotkey router 仍把 `ctrl+alt+shift+h/j/k/l` 路由到 `moveContainerToDisplay`，但浮窗执行的用户可见结果是拒绝。
- [ ] 确定性测试、contract、CLI/RPC 和文档契约全部通过；平铺显示迁移与浮窗拒绝在真机证据缺失时只记录 `BLOCKED`。

## 真机验收（待证据，不阻碍实现与提交）

- [ ] `multi-display`、`multi-space` 与 `skylight` profiles 为 PASS。
- [ ] `./scripts/real-machine-regression run --case RM-DISPLAY-003 --json` 在真实双屏多 Space fixture 上 PASS：方向和精确 DisplayID 的 target/follow/restore、目标 Window Chain 与源 Space 恢复全部符合契约。
- [ ] `./scripts/real-machine-regression run --case RM-DISPLAY-004 --json` 在真实浮动 helper 上 PASS：方向与精确 DisplayID 均得到 `requiresTilingContainer`，且 Space membership、frame、Focus Owner 与 follow-visible 状态没有变化。
- [ ] 结构化 evidence 记录 clean runtime commit、run ID、case outcome 与 profile 事实；证据补齐前不得把该 capability 写成真机 PASS。

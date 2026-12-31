# 07a2a1: StandInHostPort 接缝扩张

Status: ready-for-agent
Blocked by: 07a1b 写意图保真与后台 Space 预布局接入 Engine
Requires: none

**需要构建：** 在 `slat-platform-api` 定义完整的 `StandInHostPort` 语义接缝（覆盖 daemon 当前对 `StandInHost` 的全部调用：present/dismiss/retire、命中测试、parking/rebuild/快照状态、控件能力与事件缓冲等，按语义收口而非逐方法照搬），并让现有 daemon `StandInHost` 实现该 trait；daemon `EngineHost` 改为只依赖 trait 对象/泛型，不改变任何文件位置、不迁移实现、不改现有行为与测试身份。

- [ ] `StandInHostPort` 类型与语义定义在 slat-platform-api，api 仍只依赖 core，daemon 不依赖实现包。
- [ ] 现有 daemon `StandInHost` 实现 trait，`EngineHost` 仅经 trait 驱动，行为与既有测试全部不变。
- [ ] 既有测试身份保留，新增接缝测试；workspace 守卫/公开面更新并通过。
- [ ] 不改文件位置、不迁实现（留给 07a2a2）。

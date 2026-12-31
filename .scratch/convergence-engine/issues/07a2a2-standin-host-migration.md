# 07a2a2: StandInHost 宿主实现迁入实现包

Status: ready-for-agent
Blocked by: 07a2a1 StandInHostPort 接缝扩张
Requires: none

**需要构建：** 在 `StandInHostPort` 接缝稳定后，把 daemon `standin_host/` 运行宿主与测试迁入 `slat-platform-macos` 并实现同一 trait；合并生产两条 presenter 路径让实现包拥有唯一宿主实例；daemon 只经接缝驱动，删除 daemon `standin_host/`；行为与既有测试身份保留（测试迁入实现包或改为接缝语义测试），更新 ledger/守卫。

- [ ] 实现包拥有唯一 StandInHost 实例并实现 StandInHostPort；daemon `standin_host/` 删除。
- [ ] 生产两条 presenter 路径合并；daemon 不依赖实现包。
- [ ] 测试迁移并记 ledger；行为与全量测试通过；真机项登记待人工验收。

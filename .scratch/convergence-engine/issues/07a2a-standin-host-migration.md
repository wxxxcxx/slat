# 07a2a: StandInHost 接缝与宿主迁入实现包

Status: ready-for-agent
Blocked by: 07a1b 写意图保真与后台 Space 预布局接入 Engine
Requires: none

**需要构建：** 为替身宿主定下 daemon↔实现包接缝，把 daemon `standin_host/` 的运行宿主与测试迁入 `slat-platform-macos`；daemon `EngineHost` 不再持有 `StandInHost` 生命周期与内部状态，经 api 声明式接口/平台调用驱动替身；合并生产两条 presenter 路径使实现包拥有唯一宿主实例；保留行为与既有测试身份。

- [ ] daemon 不再持有 StandInHost 生命周期/内部状态；实现包拥有唯一替身宿主实例。
- [ ] 宿主接缝类型落在 slat-platform-api（或明确的平台原语面），daemon 不依赖实现包。
- [ ] daemon `standin_host/` 及其测试迁入实现包或改为经接缝的语义测试，ledger 同步。
- [ ] 行为与全量测试通过；真机项登记待人工验收。

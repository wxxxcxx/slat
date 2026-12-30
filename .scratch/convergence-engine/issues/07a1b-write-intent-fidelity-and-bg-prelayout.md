# 07a1b: 写意图保真与后台 Space 预布局接入 Engine

Status: ready-for-agent
Blocked by: 07a1a 把 legacy desired/write 语义迁入 core/desired 并启用 write_desired
Requires: none

**需要构建：** 恢复 live Engine 写路径的 write-intent 保真：`EngineWindowWriter` 捕获并传递 park/unpark 写顺序、axes 收窄、interactive、reach OffSpace 与 Park 的 EUI 抑制；`MacosPlatform::place` 按等价写意图执行；把后台 `ThreadedBgSpaceWorker` 的背景 Space 预布局写入接入 Engine 收敛集，消除 legacy 直写；保持既有行为与测试身份，补假时间测试，真机项登记待人工验收。

- [ ] park/unpark 顺序、axes 收窄、interactive、reach OffSpace、Park EUI 抑制在 live Engine 路径保真并有测试。
- [ ] 后台 Space 预布局不再 legacy 直写，经 Engine 收敛并受预算/台账约束。
- [ ] 既有测试身份保留，新增写意图与后台预布局测试；workspace 守卫与 test ledger 同步。
- [ ] 真机行为等价项登记「待人工验收」不写通过。

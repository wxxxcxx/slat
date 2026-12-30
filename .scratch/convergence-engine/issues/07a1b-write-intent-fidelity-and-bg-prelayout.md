# 07a1b: 写意图保真与后台 Space 预布局接入 Engine

Status: resolved
Blocked by: 07a1a 把 legacy desired/write 语义迁入 core/desired 并启用 write_desired
Requires: none

**需要构建：** 恢复 live Engine 写路径的 write-intent 保真：`EngineWindowWriter` 捕获并传递 park/unpark 写顺序、axes 收窄、interactive、reach OffSpace 与 Park 的 EUI 抑制；`MacosPlatform::place` 按等价写意图执行；把后台 `ThreadedBgSpaceWorker` 的背景 Space 预布局写入接入 Engine 收敛集，消除 legacy 直写；保持既有行为与测试身份，补假时间测试，真机项登记待人工验收。

- [x] park/unpark 顺序、axes 收窄、interactive、reach OffSpace、Park EUI 抑制在 live Engine 路径保真并有测试。
- [x] 后台 Space 预布局不再 legacy 直写，经 Engine 收敛并受预算/台账约束。
- [x] 既有测试身份保留，新增写意图与后台预布局测试；workspace 守卫与 test ledger 同步。
- [ ] 真机行为等价（Maximize/Monocle park/unpark 序列、双屏与 Space 切换重建、窄槽替身、EUI 抑制、后台 Space 预布局与 150ms settle retry）：待人工验收（未写通过）。

## Comments

- 2026-12-31 07a1b 实现（Status resolved；真机项未验收，保持 `待人工验收`）：
  - 写意图保真数据链路：`slat-platform-api::PlaceRequest` 新增 `PlaceKind { Place, Park, Unpark }`，`WriteIntent::from_place_request` 把请求无损还原为 legacy 写合同（Place 保留 axes/reach/clamping/pid/interactive；Park/Unpark 保留 interactive 并走各自的顺序/EUI 抑制合同）。`slat-engine::DesiredWindow` 新增 `DesiredWrite` 与有序 `DesiredWriteLeg` 列表；Engine 在 `place` 前按序发出 prelude legs（例如 Item #164 的 park arm），最终落点仍独占台账/写确认器。`EngineWindowWriter` 捕获完整 `WriteIntent` 并按写序累积 legs；daemon `derive_engine_desired_state` 投影到 desired，每次 converge 后清空已消费 legs（当前目标保留给 floating/memory fallback）。
  - 平台执行等价：`MacosPlatform::place` 经 `WriteIntent::from_place_request` 构造等价 `WriteIntent` 写入 `SystemWindowWriter`；`PlacementCarrier` 幂等键加入 `PlaceKind`，同帧 Park/Unpark 不被误判为 no-op；Park/Unpark 与 interactive 请求跳过 stand-in 代理选择，直接走各自的真实窗写合同。测试接缝 `HostPlatform::place` 同样按等价 intent 转发，不再无条件 `Place`。
  - 后台 Space 预布局：`BgLayoutWriteRequest` 新增 `engine_owned`；live（`engine_writes_geometry=true`）路径先把 `deferred_writes` 以 `background=true, override_memory=true` 注入共享 desired 缓冲，调用 `converge_desired_geometry_at` 由 Engine 经 `Platform::place` 以 `Reach::OffSpace` 发出并进入 ledger/confirmer，再由 worker 只做 compositor frame readback；`finalize` / Space 离开后台 / submit 失败时清理后台 desired 项。生产组合根给 `ThreadedBgSpaceWorker` 的是 `EngineWindowWriter` 捕获器而非裸 writer，worker 侧直写不再可能发生。`engine_writes_geometry=false` 的确定性 legacy 测试接缝仍保留 worker 内写分支以保持既有测试身份（生产不设此模式）。
  - 测试：保留全部既有测试身份（daemon 997、domain 452、engine 57、macos 390、api 25、cli 67、probe 96 等全绿，log `/tmp/slat-workspace-07a1b.log`）。新增：`slat-daemon engine_writes` 5 项（park/unpark 顺序与 EUI 抑制、axes 收窄 + interactive、reach OffSpace、后台预布局经 Engine 收敛/台账/确认器、后台 150ms retry 预算内重收敛与 axes 收窄）；`slat-engine` 2 项（PlaceRequest 承载 DesiredWrite、write_legs 按序先于最终落点）；`slat-platform-api` 1 项（PlaceRequest→WriteIntent 往返）；`slat-platform-macos` 1 项（同帧 Park/Unpark 区分写）。
  - 守卫/台账：`scripts/check-workspace` 公开 façade 期望同步新增字段/类型；`./scripts/check-workspace`、`./scripts/check-doc-contracts`、`./scripts/check-file-policy`、`./scripts/check-ledger` 通过；未删除/改名既有测试，test-ledger 无需替换条目（check-ledger 复核）。`cargo fmt --all`、`git diff --check` 通过；`cargo clippy -p slat-platform-api -p slat-engine -p slat-platform-macos -p slat-daemon --all-targets` 仅既有 advisory warn（新增长函数/测试行数/相似名），无 deny 级告警。
  - 残余与结构性限制：`StandInHost`/controls 迁移与 per-tick 全量状态派生归 07a2；`MacosPlatform::snapshot()` 仍返回 `Pending`、`DesiredState::intents` 尚未由 Engine 执行；domain 呈现/containment 删除归 07b；B 组定时器归 08；真机行为等价未运行，登记为待人工验收。

## Answer

- 写意图保真：`EngineWindowWriter`→`DesiredWindowWrite`→`DesiredWrite`/`DesiredWriteLeg`→`PlaceRequest{kind}`→`MacosPlatform::place`→`WriteIntent` 全链路保真 park/unpark 写序、axes 收窄、interactive、reach OffSpace 与 Park/Unpark 的 EUI 抑制；interactive/park/unpark 不走代理选择。
- 后台 Space 预布局：live 路径经 Engine 收敛集（`Reach::OffSpace`、ledger/confirmer、150ms retry 预算）并由 worker 仅做 frame readback；生产 worker 不再持有裸 writer。
- 验证：`cargo test --workspace`（`/tmp/slat-workspace-07a1b.log`：daemon 997、domain 452、engine 57、macos 390、api 25、cli 67、probe 96、slat 10/4/1）、`./scripts/check-workspace`、`./scripts/check-doc-contracts`、`./scripts/check-file-policy`、`./scripts/check-ledger`、fmt/clippy 通过；既有测试身份全部保留，新增 9 项测试。
- 真机等价项为 `待人工验收`；07a2/07b/08 边界未越界。

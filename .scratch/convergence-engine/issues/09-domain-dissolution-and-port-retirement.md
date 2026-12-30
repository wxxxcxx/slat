# 09: domain 解散收尾与旧端口退役

Status: ready-for-agent
Blocked by: 08 实现包定时器与剩余动画收单 tick
Requires: none

**需要构建：** 把 slat-domain 剩余模块逐项分类归位：core 已有对应件的删重复件（旧 tree/known_spaces 状态、rules 门面等），适配器去 daemon，真缺失小件（如 floating 分类器）才迁 core；restore/keybinding 分发去 daemon；config 类型去 slat-config。退役 WindowWriting 及包装器链与旧能力端口，Park/Unpark 收进实现包内部，接口只留 place/hide；测试按分工迁移（引擎/收敛/调度 → slat-engine + fake Platform；替身/三态/截图/动画呈现 → macos 实现包；daemon 只留编排/IPC/快捷键；真实实现集成放装配根或 macos 包）。删除 crates/slat-domain，同步 workspace 守卫、EXPECTED_DEPS、路径白名单与测试台账。

- [ ] slat-domain 目录不存在；workspace 与守卫、依赖清单同步通过。
- [ ] core 协议仅第 02 票两处变更，其余为清单内模块搬迁/可见性/导出调整，现有核心测试守护等价。
- [ ] WindowWriting 与包装器链、旧能力端口删除；Park/Unpark 不出实现包。
- [ ] 每条迁移/删除测试在覆盖账本写明去向与可执行替代 evidence；原测试名优先保留。
- [ ] 相关 crate 测试与全仓确定性套件通过。

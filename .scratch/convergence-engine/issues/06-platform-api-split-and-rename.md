# 06: platform-api 拆分与实现包改名

Status: ready-for-agent
Blocked by: 05 Engine 时间线与插值（fake Platform 验证）
Requires: none

**需要构建：** 把 ports/observation/window facts 类型迁入 slat-platform-api；把 slat-platform 改名为 slat-platform-macos 并实现 Platform 原语（先桥接既有实现），保持替身/park/toast/overlay 与呈现策略在该 crate 内。daemon 去掉对 macos 实现的直接依赖，改由 slat 二进制装配实现；同步全部 Cargo 依赖方、testkit（依赖 core + api）、workspace 守卫（新依赖集、路径白名单、Apple token/unsafe 隔离、实现包内部原语与呈现单向依赖）与测试台账。

- [ ] daemon 不再直接依赖实现包，改由组合根装配；api 只依赖 core；macos 实现包最终不依赖 domain。
- [ ] 依赖实现包与引用旧 crate 名的 4 个产品/工具 crate 与 testkit 全部迁移并通过编译。
- [ ] check-workspace 的 EXPECTED_DEPS、路径白名单与 Apple 边界守卫同步更新并通过。
- [ ] 行为不变，相关 crate 测试与守卫通过。

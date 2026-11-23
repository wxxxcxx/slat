# 02: 替身矩形不一致的两级收敛

**需要构建：** 同一趟替身对账里把替身自有窗口的 frame 与 `LayoutMemory.interaction_rect` 比较（原点 1pt、尺寸 2pt，沿用既有容差）。第一次不一致只重写一次替身 frame；同一窗口再次被观测到不一致才升级为销毁并标记待重建。矩形比较只读 Spool 自有窗口事实，不读真实应用窗口的 live frame。

**阻塞于：** `standin-unify/01`「替身内容统一为截图」、`standin-unify/02`「替身应用图标徽标」、01「发现替身贴错 Space 后销毁并在目标 Space 重建」

**Status:** ready-for-agent

**Requires:** none

**Type:** task

- [ ] 对每个已呈现替身读取其 Spool 自有 NSWindow 的 frame，与 `LayoutMemory.interaction_rect` 的缓存值按原点 1pt、尺寸 2pt 容差比较；不读真实窗口 live frame，不引入回读协议。
- [ ] 第一次矩形不一致：只重写一次替身 frame（复用 presenter 的 `present` 写 rect 路径），不 `dismiss`、不清缓存。
- [ ] 重写后同一窗口再次被观测到矩形不一致：按 01 的错位路径 `dismiss` 并标记待重建；重建 rect 取 `LayoutMemory.interaction_rect` 缓存。
- [ ] 矩形一致或只有一次偏差时，不增加重建计数、不影响 01 的连续失败阈值。
- [ ] 重写 frame 也算一次对同一窗口的连续不一致计数来源；成功命中容差后清零。
- [ ] 确定性测试：注入「替身 frame 比期望大/偏移超出容差」→ 第一次只发生一次 frame 重写、零 `dismiss`；同一窗口第二次仍不一致 → 断言 `dismiss` 且进入待重建表。
- [ ] 确定性测试：矩形在容差内（例如尺寸差恰好 2.0pt）不触发重写、不触发 dismiss。
- [ ] 确定性测试：矩形重写路径没有真实窗口写事件、没有 live frame 读取。
- [ ] `cargo test -p spool-daemon`、`cargo test -p spool-domain` 通过；提交前 `./scripts/check` 通过。

## Answer

（实现完成后填写：改动摘要、执行命令与结果。）

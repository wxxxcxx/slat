# 02: 替身矩形不一致的两级收敛

**需要构建：** 同一趟替身对账里把替身自有窗口的 frame 与 `LayoutMemory.interaction_rect` 比较（原点 1pt、尺寸 2pt，沿用既有容差）。第一次不一致只重写一次替身 frame；同一窗口再次被观测到不一致才升级为销毁并标记待重建。矩形比较只读 Spool 自有窗口事实，不读真实应用窗口的 live frame。

**阻塞于：** `standin-unify/01`「替身内容统一为截图」、`standin-unify/02`「替身应用图标徽标」、01「发现替身贴错 Space 后销毁并在目标 Space 重建」

**Status:** resolved

**Requires:** none

**Type:** task

- [x] 对每个已呈现替身读取其 Spool 自有 NSWindow 的 frame，与 `LayoutMemory.interaction_rect` 的缓存值按原点 1pt、尺寸 2pt 容差比较；不读真实窗口 live frame，不引入回读协议。
- [x] 第一次矩形不一致：只重写一次替身 frame（复用 presenter 的 `present` 写 rect 路径），不 `dismiss`、不清缓存。
- [x] 重写后同一窗口再次被观测到矩形不一致：按 01 的错位路径 `dismiss` 并标记待重建；重建 rect 取 `LayoutMemory.interaction_rect` 缓存。
- [x] 矩形一致或只有一次偏差时，不增加重建计数、不影响 01 的连续失败阈值。
- [x] 重写 frame 也算一次对同一窗口的连续不一致计数来源；成功命中容差后清零。
- [x] 确定性测试：注入「替身 frame 比期望大/偏移超出容差」→ 第一次只发生一次 frame 重写、零 `dismiss`；同一窗口第二次仍不一致 → 断言 `dismiss` 且进入待重建表。
- [x] 确定性测试：矩形在容差内（例如尺寸差恰好 2.0pt）不触发重写、不触发 dismiss。
- [x] 确定性测试：矩形重写路径没有真实窗口写事件、没有 live frame 读取。
- [x] `cargo test -p spool-daemon`、`cargo test -p spool-domain` 通过；**按 owner 指示本票未运行 `./scripts/check`、`.githooks/pre-commit` 与 `scripts/check-*`，留到整个 spec 收尾统一跑；未写成通过。**
- [ ] 真机双 Space 验收项：待人工验收（`03` 号票承载）。本票未运行真机，不记 PASS。

## Answer

### 改动摘要

运行时提交 `31a1394f`（`feat(standin): converge stand-in rect mismatches in two tiers`，工作树干净）：

- **比较来源**：在既有的「已消费 Dirty Mark 且 Gate 开放」reconcile 末尾、01 的 Space 对账之后，对每个 `presented_standins()` 的替身读取 `EngineStandIns::standin_window_frame`（Spool 自有 NSWindow 的 frame，走 presenter 已有的 `stand_in_window_frame` 默认方法）与 `LayoutMemory::interaction_rect` 缓存比较；不读真实应用窗口 live frame，不新增端口、回读协议或定时器。
- **容差**：`spool-domain` 新增纯函数 `rectangles_within_tolerance(expected, actual)`（原点 1pt、尺寸 2pt，边界值判为一致），并让既有 `in_place` 复用它；daemon 只调用该函数。
- **两级收敛**：`StandInSpaceReconciler` 新增与 01 失败计数独立的 `rect_deviations`。第一次超容差只调用一次 `standins.present(window_id, cached_rect, 当前 content)` 重写 frame，不 `dismiss`、不清截图/snapshot 缓存，记一条 `Notice`；同一已呈现替身第二次超容差走 01 的同一条 `dismiss` 路径（先捕获 content 与 snapshot target，再销毁并标记待重建），重建 rect 取 `interaction_rect` 缓存。命中容差清空该计数。
- **与 01 阈值的关系**：矩形偏差计数不参与 `rebuildCount`；但一个刚重建过的替身若仍超容差，其销毁按 01 的 `awaiting_verification` 语义计为一次失败重建，因此持续被 AppKit 夹紧时仍会在 3 次后放弃并画一次无截图占位（含徽标），不会无限「重写—销毁—重建」。放弃后的占位在目标 Space 可见性转换前不再被矩形路径触碰（rect 读取也停止）。
- **诊断**：沿用 `standin-space` category 与既有六字段（`window`、`expectedSpace`、`actualSpaces`、`standinWindow`、`rebuildCount`、`abandoned`），未新增字段；rect 重写与销毁都记 `Notice`，放弃原因按 Space/frame 区分后记 `Error`。
- **范围边界**：未改 `standin-unify` 的三态/徽标成果，未改 01 的 Space 判定与重建预算，未碰 `03` 的真机观察。

### 实现取舍（评审后确认）

- 评审的规范轴与规格轴独立指出同一问题：最初实现在每次 dismiss 时重置矩形偏差计数、且在 Space 一致时立即移除待重建条目，导致持续夹紧会无限循环、永远到不了 3 次放弃。修复方式是让矩形验证接入 01 已有的 `awaiting_verification`/`failures` 状态机：重写后保留待验证状态，第二次不一致的销毁计入失败重建；只有「矩形一致」或「没有可读矩形事实」才清除待重建条目。
- 读取失败（没有缓存 rect 或 presenter 不提供 frame）返回 `Unreadable`，不销毁、不重建，并保持 01 的原有条目清理语义；fake presenter 默认返回 `None`，因此 01 的确定性测试行为不变。
- `abandoned` 占位在 Space 一致时保留待重建条目（不再按 01 旧的「Space 一致即删除」处理），以满足规格「放弃后保持不动直到下一次可见性转换」；该分支此前没有既有测试覆盖，01 的其余行为未改。
- 矩形偏差计数按「同一已呈现替身」计；dismiss 结束该观测对象，重建后的新平台窗口从零开始，但 01 的失败计数继续约束整体轮次。

### 确定性命令与结果

在最终代码树（`31a1394f`，按 owner 指示只跑相关 crate，不跑 workspace 全量与 Swift）上：

- `cargo test -p spool-daemon` → 251 passed（新增 4 个矩形收敛测试：第一次只重写、第二次 dismiss+重建、容差边界恰好 2.0pt、持续夹紧 3 次失败后放弃且不再触碰）
- `cargo test -p spool-domain` → 188 passed（新增 `rectangle_tolerance_counts_the_exact_boundary_as_equal`）
- `cargo test -p spool-platform` → 60 + 16 passed
- `cargo check --workspace` → 通过；`cargo fmt --all -- --check` → 通过
- `cargo test --workspace`、`swift test --package-path .`、`./scripts/check`、`./.githooks/pre-commit` 与 `scripts/check-*`：**按 owner 指示本票均未运行**，留到整个 spec 收尾统一跑；本 Answer 不把它们写成通过。

新增测试钉住：第一次超容差只发生一次 frame 重写、零 dismiss；第二次同窗口仍不一致 → dismiss 且经待重建表重建（rect 与 content 来自缓存）；尺寸差恰好 2.0pt、原点差恰好 1.0pt 不触发任何动作；重写路径不产生真实窗口写事件，比较只经 Spool 自有 frame；持续夹紧在 3 次失败重建后记一次 `Error`（`abandoned=true`、`rebuildCount=3`）并停止读取/重写。

### 真机边界

- 双 Space 真机观察（错位替身销毁后只在目标 Space 重建一次）由 `03` 号票承载，本票未运行真机，保持 `待人工验收`，不记 PASS。
- 本票未改 `scripts/real-machine-regression` 或 `docs/agents/real-machine-regression.md`。

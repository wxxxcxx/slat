# A2 执行结果：Tabs 授权“是否仍当前”收敛为一个判断入口

- 基线：`main` HEAD = `433c4a1`（A1 reveal 统一已合并）。
- 分支：`wxxxcxx/tabs-permit`，单一 commit（源码、测试、ADR 0038、活跃文档、本报告）。
- 范围：只做规则审计 A2（P0）。未改 Tabs 行为，未引入 epoch 重构（C6），未改 `FocusCoordinator` 其他规则，未扩到 C3/C5。未 push、未 merge、未操作 live state；未触碰主工作区用户未提交的 `src/manager/windows.rs`。
- 最终验证：`cargo test -p spool` → **2000 passed; 0 failed; 2 ignored**（基线 1992 → +8 个测试）；`cargo test --workspace`、`cargo clippy -p spool --all-targets -- -D warnings`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo fmt --check`、`git diff --check` 全绿。

术语见文末术语表。

## 1. 统一前后：调用点与比较入口

| 维度 | 之前 | 之后 |
| --- | --- | --- |
| 手写“permit 是否仍当前”的字段子集 | **6 处**（审计口径）：`focus.rs` 2 处 + `tabs_runtime.rs` 4 处 | **0 处** |
| 同模块内另有只比 ownership 三元组的手写比较 | **2 处**（`queue_raise` 入队前检查、`request_tabs_focus` 的 marker 采纳） | **0 处**，改用 `TabsOwnership` |
| 授权判断实现 | 6+2 份字段清单 | **1 份** `TabsGrant::is_current`（5 个调用点共用）+ **1 份** `TabsOwned::is_projection_of`（ownership 写入等价） |
| 失效原因的表达 | 匿名 `or` 布尔链 | **8 个命名 `TabsStale` variant**，按固定优先级返回 |
| permit 阶段检查 | `register()` / `can_submit()` + `consume_for_submission()` 三处各自 `bool` | **1 个入口** `advance()`，由 `register`/`consume_for_submission` 共用；`can_submit` 退休 |

每个调用点现在只选择失败后果：

| 调用点 | 之前比较的字段 | 现在 | 失败后果（不变） |
| --- | --- | --- | --- |
| `focus.rs::focus_window_trigger` | owned 身份+marker generation、incarnation、selection、presentation、phase `Issued` | `tabs_raise.register(permit, &facts)` | 静默返回；不生成替代请求 |
| `focus.rs::prepare_tabs_submission` | 同上 + phase `Registered` | `tabs_raise.consume_for_submission(permit, &facts)` | `tabs_raise.clear()` + `block("tabs_raise_stale")` |
| `tabs_runtime.rs::maintain_tabs_owned`（ownership 写入） | 三元组 + marker generation | `owned.is_projection_of(next, generation)` | 写/删 marker |
| `tabs_runtime.rs::maintain_tabs_owned`（授权作废） | 投影三元组、presentation、selection | `permit.is_current(&facts)`（projection 证据） | `raise.clear()` |
| `tabs_runtime.rs::request_tabs_focus` | mode、selection、presentation、owned、incarnation | `request.is_current(&facts)` | `raise.clear()` |
| `tabs_runtime.rs::maintain_tabs_raise_permit` | selection、presentation、owned、incarnation | `permit.is_current(&facts)` | `raise.clear()` |
| `tabs_runtime.rs::queue_raise` | 三元组 | `owned.ownership() == ownership` | `raise.clear()` |
| `tabs_runtime.rs::request_tabs_focus`（marker 采纳） | 三元组 | `current.ownership() == request.owned.ownership()` | 保留请求的更旧 generation |

保留在谓词之外的两类条件（不是授权事实，故不并入）：

- **会话闸门**：`request_tabs_focus` 的 `mode == Enabled`、`maintain_tabs_owned` 的 `effects_allowed`（mode + Mission Control + initializing）。归属 ADR 0029 的 Tabs 命令上下文。
- **顺序修复**：`order_repair_attempted`（一次有界原生修复）。`diagnose_column` 的“marker 是否名字这条 strip + item”（故意忽略 column）也是另一个问题，未动。

## 2. `TabsStale` variants（按返回优先级）

1. `OwnershipReleased` — 目标当前没有 ownership，或 ownership 不可观测。
2. `OwnershipMoved { granted, current }` — 换成另一个 `(strip, column, item)`。
3. `OwnershipRewritten` — marker 携带的 presentation generation 与授权不同（仅 markers 证据）。
4. `IncarnationChanged` — 原生窗口换了 incarnation，或未知（仅 markers 证据）。
5. `PresentationAdvanced` — presentation 投影越过了授权命名的 generation。
6. `SelectionAdvanced` — 记住的选择越过了授权命名的 revision。
7. `GrantReleased` — raise state 不再持有这张授权。
8. `GrantAdvanced` — 授权已越过本决策需要的阶段。

两种证据等级显式命名而不是靠子集隐式表达：`TabsAuthEvidence::Markers { owned, incarnation }`（admission / submission / 确认后）与 `TabsAuthEvidence::Projection { owned }`（ownership 投影 pass 在本帧 marker 与原生读回写入之前运行，只能判投影）。`TabsAuthFacts` 的两个计数器由构造函数从 `TabsSelectionState::revision` / `TabsPresentationState::generation` 直接读取，调用点无法把两个 `u64` 放反，也无法陈述自己没有读到的计数。

## 3. 测试矩阵

谓词层（`src/ecs/tabs_runtime.rs`，不需要 `World`）：

| 测试 | 覆盖 |
| --- | --- |
| `a_grant_is_current_only_while_every_observed_dimension_holds` | 有效路径；ownership released/moved、marker generation、incarnation（变更与未知）、presentation、selection 逐一变异 → 对应 variant |
| `the_projection_judges_only_the_dimensions_it_can_observe` | projection 证据等级对共享维度答同一结论，跳过 marker-only 两维 |
| `the_first_failing_dimension_decides_the_reported_reason` | 多字段同时失效时的固定优先级（4 组） |
| `a_queued_request_and_an_issued_permit_are_judged_the_same` | `TabsFocusRequest` 与 `TabsRaisePermit` 在 10 组 facts 上答案一致 |
| `the_raise_state_advances_only_the_grant_it_still_holds` | 失效查找不消耗授权；重复注册 = `GrantAdvanced`；重复消费 = `GrantAdvanced`；`clear()` 后 = `GrantReleased` |
| `a_marker_states_a_projection_only_at_the_same_identity_and_generation` | ownership 写入等价（同一 identity+generation 为真，换 generation / 换 strip / 换 column / 换 item 为假） |

调用点后果层（`src/tests/command_dispatch.rs`）：

| 测试 | 覆盖 |
| --- | --- |
| `tabs_submit_revalidation_rejects_stale_ownership_generation_incarnation_and_selection`（扩为 5 维） | ownership、presentation、**marker generation（新增）**、incarnation、selection 逐一变异：无 `focus_with_raise`、无 raise、permit 被清、未记为 confirmed、blocker 为 `tabs_raise_stale` |
| `the_ownership_projection_clears_a_grant_it_no_longer_publishes`（新增） | projection 证据等级：presentation generation 被替换后，`maintain_tabs_owned` 清掉授权 |
| `the_grant_comparison_lives_in_one_implementation`（新增，静态断言） | `focus.rs` 不再出现 `presentation_generation` / `selection_revision` / `can_submit`；`tabs_runtime.rs` 只有一处 `fn is_current` |
| 既有 pin 全部不变并通过 | `tabs_grant_stales_on_selection_or_ownership_change`、`submitted_tabs_permit_cannot_authorize_a_second_focus_or_raise`、`stale_generation_before_native_submission_is_refused`、`queued_tabs_focus_revalidates_stale_permit_at_submit`、`tabs_focus_exhaustion_clears_raise_permit`、`selection_revision_refreshes_every_tabs_member_generation`、`direct_tabs_raise_requires_the_exact_tabs_grant` |

编译期保证（比静态断言更强）：`TabsRaisePermit` 与 `TabsFocusRequest` 的字段改为模块私有，`TabsFocusRequest` 新增 `new(...)` 构造器。`focus.rs` 因此**无法**再手写任何授权字段比较；`TabsOwned` 的字段私有，外部只能通过 `ownership()` / `presentation_generation()` / `is_projection_of()` 提问。

## 4. 残余风险

1. **`effects_allowed` 与 `mode == Enabled` 仍是两处独立闸门。** 它们不是授权事实（归 ADR 0029），所以本次没有合并；这也意味着“会话不许动”和“授权过期”在诊断上仍只体现为同一个 `tabs_raise_stale` blocker（除 `request_tabs_focus` 静默清空外）。要把两者区分成不同 blocker，属于 C5 的工作。
2. **`OwnershipRewritten` 在真实序列里几乎总是与 `PresentationAdvanced` 同时或之后失效。** 它的独立价值是防住 C6 里最易忘的那份 `TabsOwned.presentation_generation` 拷贝；只有在 marker 被单独改写时才单独触发（目前仅测试能构造）。因此它是防御性维度，不是常见路径。
3. **`TabsStale` 目前不进入任何诊断输出。** 既有测试断言 blocker 字符串恰为 `tabs_raise_stale`，本次不改字符串；variant 只在测试与将来的诊断读取。若要把它写进 `focus_diagnostics`，是独立的一小步，需要新的日志断言。
4. **`TabsAuthEvidence::Projection` 的弱检查是有意的。** 如果将来有人在 projection pass 之前就写 marker 或原生读回，这个等级会漏判；`is_current` 的形状不变，但该调用点的证据等级需要重新选择。ADR 0038 记录了这条理由。
5. **未验证真机行为**：本次是纯谓词提取，全部验证是单元/系统测试（mock `WindowManager`）。没有运行 live 的 Tabs 点击/step/raise。

## 术语表（Glossary）

- Tabs 授权（Tabs raise grant）：一次 Column Tabs 选择获得“聚焦并抬起代表窗口”的许可，即 `TabsFocusRequest` / `TabsRaisePermit`。
- ownership marker（所有权标记）：`TabsOwned` 组件，表示某个窗口当前属于某个 (strip, column, item)。
- incarnation（原生窗口代次）：`WindowIncarnation`，同一个窗口 id 被系统重用时的区分值。
- selection revision（选择修订号）：`TabsSelectionState::revision`，记住的选择每真实变更一次 +1。
- presentation generation（呈现代次）：`TabsPresentationState::generation`，呈现投影每次重算 +1，并写入 marker。
- facts（事实集合）：`TabsAuthFacts`，一次决策点观测到的证据等级 + 两个计数器。
- evidence level（证据等级）：`TabsAuthEvidence`，区分“读 marker + 原生窗口”与“只读本帧投影”两级严格度。
- stale（失效）：授权不再对应当前状态，返回一个命名 `TabsStale`。

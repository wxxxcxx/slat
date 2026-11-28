# 01: 预览遍历与交互式落地共享同一几何计算

**需要构建：** 一个准备性重构（显式 preparatory，紧随用户可见切片）：把交互式落地（MouseUp 一次三态判断 + 逐叶 frame 计算）的几何计算抽成可复用的「预览遍历」——同一棵树、同一份缓存约束（`LayoutMemory` 的 WindowLimits / live frame 缓存），产出逐窗口 LayoutEffect 列表，写入目标可参数化为真实窗口写入或呈现 sink（替身）。本票不改变任何用户可见行为。

Blocked by: none

Requires: none

Status: resolved（2026-11-28 实现轮完成，提交 5b37868d）

Type: task

## 验收标准（写死）

- [x] 交互式落地的外部行为不变：现有 recording-writer 测试与 daemon fake 测试全绿，零行为 diff。
  - 重构前基线：spool-domain 317 / spool-daemon 570 / spool-platform 233；重构后同树提交：319（+2 新增预览测试）/ 570 / 233，全绿。零行为 diff 由既有套件证明：`apply_interactive_layout` 的全部 recording-writer / RecordingStandIns 断言（reveal-first 次序、拒绝保留替身、skip 计数、transition 语义）原样通过，daemon fake 测试无一改动。
- [x] 新增确定性测试：对同一输入（树、比例、缓存约束），预览遍历产出的逐窗口 frame 与随后一次交互式落地写出的 frame 完全一致（这是「无二次跳动」的确定性表达）。
  - `layout::tests::preview_traversal_matches_the_following_interactive_landing`：3 窗 dwindle，settle 后对根 Split `adjust_ratio` 模拟一次拖拽 tick；断言 preview 的 changed 集合 == `report.written_windows`（含树序），每个 PlaceRealWindow 预览 frame 出现在 writer 落地写入中；落地收敛后再次 preview 全部 unchanged、再次落地零写入（skipped == entries）。覆盖 TargetChanged / InitialTarget 报告语义。
  - `layout::tests::preview_traversal_matches_the_landing_when_a_window_crosses_into_a_proxy`：容器压过 min 约束跨入 Snapshot Proxy 时，preview 的 `proxy_rect` == 落地替身呈现 rect（ADR-0021 先覆盖后停车；park 目标 = `effect.frame()` == `transition.to`）。
- [x] 预览遍历不做任何真实窗口写入、不做 AX 读、不等待 readback（ADR-0014 §4 的既有约束原样适用于预览路径）。
  - 结构保证：`preview_interactive_layout(&ContainerTree, Rect, &LayoutMemory, &dyn TransitionPolicy)` 无 writer / desktop / standin 参数，`&LayoutMemory` 不可变。测试断言 preview 前后 desktop 事件流为空（零读）、零写入、零替身呈现、memory 逐位相等（PartialEq clone 对比）。无 readback 等待点（无任何阻塞调用）。
- [ ] 真机项：无（本票纯确定性）。

## Answer

- 实现位置：`crates/spool-domain/src/layout.rs`。`apply_interactive_layout_with_policy` 拆成纯几何遍历 `preview_interactive_layout`（新增公开类型 `InteractivePreview` / `InteractivePreviewEntry`，`LayoutEffect` 由 `pub(crate)` 转 `pub`，见 `crates/spool-domain/src/lib.rs` re-export）与落地写相位 `apply_interactive_preview`（私有，消费 changed entries 走 `WindowWriting`）。写入目标留在调用方——拖拽预览（票 02）将把同一份 entries 喂给替身呈现端口，不新增端口层（ADR-0040「新 seam 唯一」）。GLOSSARY.md 新增术语「Interactive Preview Traversal（交互预览遍历）」。
- 语义等价性：逐叶 effect 计算只读各窗口自身的 `last_applied` / `window_facts`，先算全部 entries 再逐个写不改变任何窗口的输入；落地报告（layouts / skipped / writes / window_results / written / accepted）逐字段保持原形。
- 提交：`5b37868d`（pre-commit 全套 workspace 护栏通过，未用 `--no-verify`）；rebase `refs/heads/main`（67ae245a）无冲突，rebase 后 domain/daemon/platform/testkit 全绿（日志 `/tmp/spool-t01-rebase.log`）。
- 测试：`cargo test -p spool-domain -p spool-daemon -p spool-platform`（319+570+233+91）；`cargo fmt --all` / `cargo clippy -p spool-domain` 干净。
- 工具：ast-grep（定义/类型检索）+ 逐段 Read；serena 本轮未启用（纯结构性检索，ast-grep + rg 已覆盖，未降级语义检索场景）。
- 附带：spec.md 四个开放问题已按 owner 裁决写入（级联集合；500ms 刷新 + 抑制 ResizeRequest 联动；替身保留到 reconcile 收敛；Slot Drag 不做），spec 与票 02–04 状态转 ready-for-agent。

## Comments

- 2026-11-28 设计轮创建。依据 `.scratch/follow-resize/spec.md` 实现决策「新 seam 唯一」与 ADR-0040。
- 2026-11-28 实现轮（w-implement）：见 Answer。测试台账无删改（纯新增 2 个确定性测试），无需 ledger 更新。

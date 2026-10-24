# Spool Documentation

## Guides

- [Development loop](DEVELOPMENT.md)
- [Configuration](CONFIGURATION.md)
- [Window admission and layout policy](WINDOW_POLICY.md)（含两张判定路径图）
- [Window admission rule set: synthesis from measurements](research/window-admission-rule-set-2026-09-18.md)（规则待定）
- [Lua scripting](SCRIPTING.md)
- [Query and subscribe format](QUERY_AND_SUBSCRIBE_FORMAT.md)
- [Logs and diagnostic information plan](LOGGING.md)
- [Built-in bar](BAR.md)
- [Nix installation](NIX.md)
- [Window lifecycle probe](examples/window_lifecycle_probe.md)
- [Release verification](RELEASING.md)

## Architecture

- [Architecture guide](ARCHITECTURE.md)
- [Domain glossary](CONTEXT.md)
- [Architecture decisions](adr/)
- [Space handover as the only native identity evidence (ADR 0013)](adr/0013-space-handover-only-native-identity.md)
- [A position mode decides where the focused window sits; the strip offset is state (ADR 0014)](adr/0014-position-mode-and-strip-offset-state.md)
- [The strip is a scrollable surface (ADR 0017)](adr/0017-the-strip-is-a-scrollable-surface.md)
- [Attention transitions are raw events; settling is the subscriber's job (ADR 0019)](adr/0019-attention-transition-events.md)
- [Window borders and inactive dimming are removed (ADR 0021)](adr/0021-no-window-borders-or-inactive-dimming.md)
- [Spool does not own a floating window's geometry (ADR 0015)](adr/0015-floating-geometry-belongs-to-the-platform.md)
- [Declarative, state-driven window management](adr/0006-declarative-state-driven-window-management.md)
- [Declarative state model and migration map](wayfinding/declarative-state/map.md)
- [Declarative state implementation specification index](wayfinding/declarative-state/spec.md)
- [Declarative column-width implementation and verification](wayfinding/declarative-state/implementation.md)
- [From state to desktop layout](wayfinding/geometry-projection/map.md)
- [Same data through one read path](wayfinding/read-path-consistency/map.md) — 18 处「同一事实多条读取路径」的收口 effort，证据见审查文档。
- [Explicit intent ownership and bounded realization](adr/0007-explicit-intent-ownership-and-realization.md)
- [An identity source falls back in place; the entity outlives it (superseded by ADR 0013)](adr/0012-identity-source-fallback-keeps-the-entity.md)
- [Resource CLI and native inspection contract](NATIVE_INSPECTION.md)
- [Resource CLI implementation plan](CLI_IMPLEMENTATION_PLAN.md)

## Research

- [Anchor lineage: inheriting chrome identity across a tab-bar collapse](research/anchor-lineage-2026-09-19.md)
- [How other macOS window managers handle native tabs](research/other-macos-wms-native-tabs-2026-09-19.md)
- [Measured: the 1325/1326 Space handover edge as a native-tab identity signal](research/space-handover-signal-2026-09-19.md)
- [Making native tabs transparent to the layers above: encapsulation design](research/tab-transparency-design-2026-09-19.md)
- [Window exclusion policy: DockDoor and AltTab](research/window-exclusion-policy.md)
- [Window tiling policy: yabai, AeroSpace and Rift](research/window-tiling-policy.md)
- [Window identity in peer tools: yabai, Rift and PaperWM.spoon](research/window-identity-yabai-rift-paper-2026-09-18.md)
- [Window identity: number reuse, NSWindow.windowNumber and CFHash(AXUIElement)](research/window-identity-2026-09-16.md)
- [Transient input jitter: status and cure direction](research/transient-input-jitter-2026-10-17.md)（开放问题）
- [Bar click to window switch latency](research/bar-click-focus-latency-2026-09-12.md)
- [Native tabs as one layout window](research/native-tab-platform-observation-2026-09-11.md)
- [macOS window capability matrix](research/macos-window-capability-matrix.md)
- [Private `SLSOrderWindow`: signature, permission and local measurements](research/sls-order-window-research.md)
- [What private SkyLight/CGS/SLS/AX calls cover with SIP on](research/sip-on-private-api-2026-09-17.md)
- [macOS window properties](research/macos-window-properties.md)
- [macOS window control backends](research/macos-window-control-backends.md)
- [Focus acquisition and control](research/FOCUS_REFERENCE_RESEARCH.md)
- [Floating window actions](research/FLOATING_WINDOW_ACTIONS_RESEARCH.md)
- [Native Spaces migration assessment](research/NATIVE_SPACES_MIGRATION_ASSESSMENT.md)
- [Private Spaces API projects](research/MACOS_PRIVATE_SPACES_API_PROJECTS.md)

## Reviews

- [代码改进轮次 2026-10-09](reviews/improvement-backlog-2026-10-09.md) — 六项改进的实施与入库记录：`pid` 私有偏移、错误体系、准入拒绝码、测试抽离、`util::Color`，加上由此发现的日期矛盾与 `pub(crate)` 过宽；逐项带提交号与验证结果，并更正原追踪清单中与代码不符的四处表述。
- [同一数据的多种读取路径（代码一致性审查）](reviews/code-read-path-inconsistency-2026-10-06.md) — 18 处「同一事实多条读取路径」：可用视口两份实现、`Display::bounds()` 坐标系混用、`Windows` 四个 frame 访问器、选中 Tab 双写、活动工作区五写入者、配置回退与解析各自重复。全部定位到行号并分级。
- [全屏往返列宽保留 / Bar 概览隐藏：实现与验收](reviews/fullscreen-width-and-bar-overview-acceptance-2026-10-01.md) — 两项独立修复：列宽随窗口跨全屏往返保留（显式意图压过 config 规则），概览期间隐藏 Bar 以消除假承诺按钮。各有判别测试与真机验收。
- [焦点激活一次尝试政策：问题分析与处置决定](reviews/focus-policy-2026-09-26.md) — 六条已核实缺陷（含门卫日志缺失、Unconfirmed 永不终结）；处置为修终态分类与抑制作用域，不放宽门卫。
- [Refactor acceptance, 2026-09-25](reviews/refactor-acceptance-2026-09-25.md) — all four review follow-ups implemented and accepted: exit-restore padding space, completed-focus stacking gate, cancellable Lua startup handshake, architecture doc cleanup. Each carries a regression that fails without its fix.
- [Whole-code review, 2026-09-25](reviews/whole-code-review-2026-09-25.md) — exit padding and stacking regressions reproduced; startup cancellation and architecture consistency findings.
- [Open documentation items, consolidated 2026-09-24](reviews/open-items-2026-09-24.md) — remaining work, acceptance gaps, deferred items, and stale status reconciliation.
- [Native-tab border and Bar presentation diagnosis / repair plan](reviews/native-tab-presentation-plan-2026-09-20.md)
- [Native-tab presentation acceptance](reviews/native-tab-presentation-acceptance-2026-09-20.md) — passed: Finder/Ghostty normal and rapid switching, tab close, fullscreen focus and hidden-Space reflow; final build and evidence recorded.
- [Hidden-Space native move/resize experiment](reviews/hidden-space-layout-native-write-test-2026-09-20.md)
- [Hidden-Space layout convergence implementation](reviews/hidden-space-layout-implementation-2026-09-20.md)
- [Fullscreen restoration focus and motion acceptance](reviews/fullscreen-focus-motion-acceptance-2026-09-20.md)
- [Finder teardown-before-handover fix](reviews/native-tab-finder-retirement-fix-2026-09-20.md)

- [Native-tab acceptance evidence audit](reviews/native-tab-acceptance-audit-2026-09-20.md)

- [Handover-only implementation and live-test handoff](reviews/native-tab-handover-only-implementation-2026-09-20.md)
- [Native tab handover acceptance: Ghostty and Finder pass](reviews/native-tab-handover-only-acceptance-2026-09-20.md)
- [Historical native-tab failure: Finder selected-close (subsequently fixed)](reviews/native-tab-concurrent-desktop-verification-2026-09-20.md)
- [Native tab fix verification: Finder selected-close fixed](reviews/native-tab-fix-verification-2026-09-20.md)
- [Native tab final acceptance: authoritative teardown](reviews/native-tab-final-acceptance-2026-09-20.md)
- [Native tab OMP follow-up: close residuals, edge coverage](reviews/native-tab-omp-followup-2026-09-20.md)

- [Native tab implementation/documentation consistency review](reviews/native-tab-code-doc-consistency-2026-09-20.md)
- [Historical native-tab failure: Ghostty and Finder (superseded by final acceptance)](reviews/native-tab-live-verification-2026-09-20.md)

- [Window management live test](reviews/window-management-live-test-2026-09-19.md)
- [Multi-tab window adaptation: Safari, Finder, Ghostty](reviews/multi-tab-adaptation-2026-09-19.md)
- [Resource CLI and native inspection design review](reviews/resource-cli-design-review-2026-09-13.md)
- [Main program boundary review](reviews/main-program-boundaries-2026-09-07.md)
- [Release readiness](reviews/release-readiness.md)
- [Code reviews and refactor reports](reviews/)

See the [repository README](../README.md) for the project overview and
[agent instructions](../AGENTS.md) for contribution conventions.

- [Resource CLI implementation review](reviews/resource-cli-implementation-review-2026-09-13.md)

- [Hidden-Space layout coordinator acceptance](reviews/hidden-space-layout-acceptance-2026-09-20.md) — hidden native reflow, width write, fullscreen return focus and motion.
- [Hidden-Space AX omission follow-up](reviews/native-tab-hidden-neighbor-followup-2026-09-20.md) — same-window availability qualification and regression tests.

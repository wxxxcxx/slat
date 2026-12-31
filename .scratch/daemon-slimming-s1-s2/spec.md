# slat-daemon 瘦身：S1 + S2

Status: ready-for-agent

## 问题陈述

`slat-daemon` 已把收敛引擎拆出，但生产代码里仍保留无生产的死代码，以及 `slat-platform-api` 中的 macOS 视觉/呈现规格和重复类型。S1/S2 只处理两类已审计确认、可独立完成的残留：

- daemon 中 `semantic` 模块没有生产调用方，仍占据编译与测试面。
- `slat-platform-api` 公共面同时存在 macOS 风格呈现规格与旧 Toast 类型；`SplitDividerHover` 已无生产调用方，`FloatingLayer` 逐方法转发 core 的 `CoreFloatingLayer`，造成重复实现和跨 OS 词汇泄漏。

S3 及之后的业务决策、Space、Rules、Maximize、手势、渲染迁 core/macos 不在本规格范围。

## 解决方案

### S1：删除死 semantic 模块

删除 daemon 的 `semantic` 目录和模块声明。若删除导致测试身份消失，按仓库 issue tracker 规则更新 `.scratch/rust-core-rewrite/test-ledger.toml`，把被删测试身份指向现有 core/engine 替代 evidence，不伪造覆盖。

### S2：清除 platform-api 内的 macOS 视觉/呈现规格与重复 Toast 类型

把 `StandInPresentationSpec`、`StandInControlsPresentationSpec` 等 macOS 风格视觉规格与 Toast/Backdrop 呈现实现归入 `slat-platform-macos`；`slat-platform-api` 只保留跨 OS 通用语义 DTO，以 `presentation.rs` 的 `ToastText`/`ToastSpec` 为 canonical。删除无生产调用方的 `SplitDividerHover`、与 `CoreFloatingLayer` 重复的 `FloatingLayer` 转发层，以及 `legacy/presentation/standin.rs` 的 Apple 风格常量（仅搬家，数值不变）。

迁移 `slat-platform-macos`、`slat-daemon` 的调用点。S2 与 S3+ 的 legacy 文件按路径分工，不修改 S3 以后模块；对 `legacy/mod.rs` 只做最小导出调整。

## 用户故事

1. 作为维护者，我希望 daemon 不再编译无生产引用的 `semantic` 模块，以便看门狗和测试计数反映真实生产面。
2. 作为维护者，我希望删除死测试时 test ledger 仍能解释每一条迁移，以便验收和后续重构可追溯。
3. 作为架构守卫者，我希望 `slat-platform-api` 不导出 `PresentationMaterial`、`PresentationWindowLevel`、`StandInPresentationSpec`、`ToastPresentationSpec` 等 macOS 视觉/平台词汇，以便接口保持跨 OS 通用。
4. 作为实现包维护者，我希望 stand-in 视觉规格与 Toast 呈现实现位于 `slat-platform-macos`，以便实现细节不再反向污染接口层。
5. 作为 daemon 维护者，我希望只保留一套 canonical Toast DTO 与一次迁移边界，以便不再维持两套 `ToastText`/Toast 规格及双向翻译。
6. 作为维护者，我希望删除无调用方的 `SplitDividerHover` 和重复的 `FloatingLayer` 转发层，以便不保留第二套状态机/委托层。
7. 作为真机验收者，我希望 S2 搬家保持视觉数值与替身/动画语义不变，以便 `core` 真机 suite 仍为 18 PASS / 0 FAIL / 9 BLOCKED（现有硬件限制不变）。

## 实现决策

- S1 直接删除 daemon 的 `semantic` 模块目录与实例化入口；生产引用必须为 0；测试删除/迁移要同步 `test-ledger.toml`。
- S2 的 canonical Toast/呈现语义保留在 `slat-platform-api` 的通用接口面；macOS 视觉规格与具体呈现实现归 `slat-platform-macos`。不新增抽象层，优先移动现有类型、删除重复定义和转发。
- `StandInPresentationSpec`/Controls/Toast/Backdrop 视觉常量只搬家，数值、默认值、缓动/动画参数与现有行为不变。
- `SplitDividerHover` 删除；如果现有测试覆盖仍有价值，迁移到 macos/daemon 现有 overlay reveal 状态机测试，保留行为验证。
- `FloatingLayer` 的类型/分类缓存按归属归位，删除对 `CoreFloatingLayer` 的逐方法转发 wrapper；不要复制 core 的排序/recency 逻辑。
- 对 `legacy/mod.rs` 的修改保持最小，不与 S3 的 legacy 目录重排混在一起。

## 测试决策

- S1：`cargo test --workspace` 与 `./scripts/check` 必须通过；删除测试身份时 `./scripts/check-ledger`（或 `./scripts/check` 内 ledger 检查）通过。
- S2：先跑 `cargo test -p slat-platform-api -p slat-platform-macos`，再跑全 workspace 与 `./scripts/check`；不删除替身/动画相关测试，必要时迁移到实现包并保持原断言。
- 真机：S2 完成后执行 `./scripts/real-machine-regression run --suite core --json`；只接受 `FAIL=0`，基线 18 PASS / 0 FAIL / 9 BLOCKED（单显示器/单 Space 限制不得写成 PASS，也不新增人工验收项）。
- 逐条验收命令的实际输出须写入对应 ticket 的 Answer；不得只写“跑通了”。

## 不在范围内

- S3 及之后：业务决策迁 core、Space/Rules/Maximize/Floating/Execute/Focus 迁移、Overlay Reveal/Toast/StandIn 协议/动画时间线/SkyLight handover 迁移、平台写入策略清理。
- 任何替身/动画逻辑的删除或弱化。
- 新增架构层或抽象层。
- 人工真机视觉项验收。

## 补充说明

审计依据：`docs/audits/daemon-slimming-audit.md`（基线 `603cd815`）。S1、S2 无依赖，可在各自独立 worktree/分支并行执行；每票独立提交，提交信息标注 `S1`/`S2`。

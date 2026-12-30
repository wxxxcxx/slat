# 02: 拆分核心 crate 并建立单向依赖护栏

Status: resolved
Blocked by: none
Requires: none

**需要构建：** 在 workspace 内建立独立的核心 crate，仅承载纯窗口管理领域真值与核心状态类型，不依赖呈现层、平台层或任何 IO/时钟能力；将呈现、能力端口与过渡编排留在外层，并通过 workspace 机械守卫强制单向依赖与公开面边界，使核心 crate 能够独立编译与毫秒级测试。

- [x] 建立独立核心 crate（`publish = false`，`#![forbid(unsafe_code)]`），不依赖呈现层、平台层、daemon、IPC 或配置解析 crate。
- [x] 明确呈现层与平台层的单向依赖关系：呈现层单向依赖核心（只读视图/语义命令类型）与呈现端口 trait，平台层单向依赖核心并实现端口，不存在呈现层与平台层的循环依赖。
- [x] 同步更新 workspace 边界守卫（依赖图白名单与公开文件白名单）及测试工具 crate 依赖，使任何向核心引入呈现或平台依赖的改动被 `./scripts/check` 机械拦截。
- [x] 核心 crate 可独立执行 `cargo test`，且全仓编译与现有确定性测试全部保持绿灯，无用户可见行为变化。
- [x] 遵守 clippy deny 档、生产文件长度与数字后缀模块基线，不新增豁免。

## Answer

- 新建独立核心 crate `crates/slat-core`（`publish = false`、`#![forbid(unsafe_code)]`、零外部依赖与零 workspace 依赖），迁入纯窗口管理领域真值与核心状态类型：`geometry`、`ids`、`display`、`space_lifecycle`、`navigation`、`chain`（`WindowChain` / `SlotProfile`）、`focus`（`SplitOrientation` / `FocusDirection` / `FocusOwner` / `FocusCommand`）与 `layout_params`（`LayoutPadding` / `FocusWrapping` / 比例常量）。
- 绞杀者过渡期由 `slat-domain` 承载呈现、能力端口与过渡编排并单向依赖 `slat-core`（重导出保持下游零破坏）；`slat-platform` 与 `slat-testkit` 单向依赖 `slat-core` + `slat-domain`，不存在呈现层与平台层的循环依赖。
- 更新 `scripts/check-workspace`（`EXPECTED_DEPS`、`PUBLIC_FILE_ALLOWLIST`、`EXPECTED_PUBLIC_FACADE` 及新增 `check_core_invariants()` 机械拦截核心对 workspace 依赖、缺少 `#![forbid(unsafe_code)]` 或生产代码引入 IO/时钟/线程 API）、`scripts/real-machine-regression` 路径规则与 `.scratch/rust-core-rewrite/test-ledger.toml`（登记 56 个迁移单测与 `cargo test -p slat-core` 证据）。
- 验证：`cargo test -p slat-core`（56 passed，0.00s）、`cargo test --workspace`（2,193 passed）、`swift test --package-path .`（15 passed）、`./scripts/check`、`./scripts/test-fast` 与 `./scripts/build` 全部通过。

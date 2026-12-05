# Spool 数字后缀模块清理规格（分层长度护栏、禁新增数字后缀、按语义重切测试）

> **Status:** `ready-for-agent`（Ticket 01 已落地：分层文件长度护栏、数字后缀基线、`AGENTS.md` 更新；Ticket 02–05 待做）

## 问题陈述

`crates/spool-daemon/src/engine_host/tests/` 里有 **61 个文件名以 `_<数字>.rs` 结尾**的模块：58 个测试分块（`commands_2.rs`、`transition_9.rs` 之类）加 3 个夹具分块（`support/helpers_2.rs`、`helpers_3.rs`、`helpers_4.rs`；同目录的 `helpers.rs` 没有数字后缀，不计入）。它们不是按被测行为组织的，是按提交时间「凑够 480 行就切一刀」切出来的：

1. **同一个主题被切成 3–8 个文件。** `transition` 有 `transition_2.rs` 到 `transition_9.rs`（8 个、3,210 行、35 个用例），`commands` 有 `commands_2.rs` 到 `commands_8.rs`（7 个、2,773 行、56 个用例）。`commands_5/6/7` 甚至是同一个子主题「跨显示器/跨 Space 移动后跟随焦点」的连续切分。
2. **尾块只有 1–2 个用例。** `rules_5.rs` 62 行 1 个用例，`park_4.rs` 62 行 2 个用例，`commands_8.rs` 85 行 2 个用例。这类文件的名字不携带任何信息，只能靠打开看才知道测什么。
3. **夹具符号位置不可见。** `support/mod.rs` 用三条 `pub(crate) use helpers_N::*;` 把四个分块的 73 个助手合并导出，调用方无法从符号名判断它定义在哪个文件里。
4. **数字后缀会继续增殖。** 拆分之后新增的 `transition_9.rs`（2026-12-04，#138b）证明：只要没有护栏，下一次「文件快 500 行了」的直觉反应仍然是加个 `_10`。

成因不是有人偏爱数字，而是**结构**：595 个用例全部挂在 `EngineHost` 的 `#[cfg(test)] mod tests` 下，共享 `use super::*` 才能摸到 `EngineHost` 的私有字段与私有方法。按文件体积机械切分是当时唯一不需要重新设计可见性的做法。

## 解决方案

分四层推进，每层独立可验收：

1. **护栏层（Ticket 01，已完成）**：把文件形状护栏从 `scripts/check` 抽成 `scripts/check-file-policy`，文件长度按「生产 500 行 / 纯测试 1000 行」分层；新增数字后缀禁令与 `scripts/numbered-module-baseline.txt`（登记现有 61 个，只许减少）；护栏自测 `scripts/test-file-policy` 由 `scripts/check` 每次调用。`AGENTS.md` 同步。
2. **夹具层（Ticket 02）**：把 `support/helpers_2/_3/_4.rs` 按职责重切成有名字的模块（世界构造、记录型 fake、拖动/悬停夹具），去掉 `pub(crate) use ...::*` 的 glob 合并。
3. **测试分块层（Ticket 03–05）**：58 个测试分块按**被测行为**重切成有名字的文件，每批一张票，每张票内部按主题分组迁移，测试体字节级不变。
4. **收尾**：三批完成后 `scripts/numbered-module-baseline.txt` 应为空（只剩注释），Ticket 01 的禁令从此对全仓生效。

分层长度护栏是这套清理的**前置条件**：没有 1000 行的测试上限，重切时每个主题目录里的聚合文件会立刻撞 500 行上限，逼迫作者再次机械切分。

## 用户故事

1. 我要改「跨 Space 移动后焦点跟随」的行为。以前我得先猜它在 `commands_5.rs`、`commands_6.rs` 还是 `commands_7.rs`，三个都打开才找到。清理后我看到 `tests/commands/focus_following.rs` 就知道该读哪个。
2. 我要核对一个夹具函数定义在哪。以前 `helpers_2/_3/_4` 三选一靠搜。清理后它叫 `tests/support/fakes.rs`，看名字就够。
3. 我要给一个 900 行的测试模块加用例。以前它会被切成 `_2`，现在测试上限 1000 行，我可以在同一文件里加完。
4. review 别人的 PR 时，`scripts/check` 会直接告诉我「你新增了 `space_8.rs`，请按语义命名」，不用我在 review 里重复说。

## 实现决策

1. **护栏抽成独立脚本 `scripts/check-file-policy`，`scripts/check` 第一步调用它。** 理由：两段 while 循环 + 三份基线原本内联在 `scripts/check` 里，无法单独测试；抽出来才能用 `scripts/test-file-policy` 在临时树上验证「501 行生产文件 FAIL、1001 行测试文件 FAIL、新 `_2.rs` FAIL、基线只许收缩」。
2. **「纯测试文件」按路径判定，不看内容。** 规则：路径含 `tests/` 段、文件名为 `tests.rs`、或文件名以 `_tests.rs` 结尾。理由：内容判定（是否整份都在 `#[cfg(test)]` 里）会与 `scripts/check-doc-contracts` 的 `cfg_test_regions` 形成两套语义；路径判定与仓库现有布局一一对应（验证过：`crates/**/tests/` 下没有生产模块，唯一例外 `supervisor/hook.rs` 由 `#[cfg(test)] mod hook;` 声明，但它不在 `tests/` 段下，按生产 500 行计，当前 75 行不受影响）。
3. **数字后缀基线记录完整路径，不记录行数。** 理由：这些文件的使命是消失，记录行数会诱使「先长大再清理」。条目被删（文件重命名或移走）时打印 NOTE 要求移除，与 `file-length-baseline.txt` 的缺失条目语义一致。
4. **禁令在文件层生效，不在 `mod` 声明层生效。** 理由：`mod space_2;` 与 `space_2.rs` 一一对应，检查文件已经覆盖；检查 `mod` 声明需要解析 Rust，`scripts/` 下的护栏是 POSIX shell，不引入编译器依赖。
5. **清理顺序先夹具后测试分块。** 理由：测试分块重切后要按职责引用夹具，先把夹具整理成有名模块，测试侧迁移时不必再动两层。
6. **测试体字节级不变。** 每张清理票只做三件事：移动用例、调整 `super::` 深度、把需要的项放宽成 `pub(crate)`（或 `pub(super)`）。用例身份（`路径::函数名`）只在最终命名确定时改变，并在同一提交更新 `.scratch/rust-core-rewrite/test-ledger.toml`。
7. **迁移提交需要同步账本。** `scripts/check-ledger --staged` 把「文件里测试消失」判定为删除；重切时必须把账本里对应 suite 的 `replacement` / `evidence` 指向新路径，否则 pre-commit 拒绝。账本里还有 119 处引用已不存在的 `engine_host/tests.rs::…`，属于 Ticket 03–05 的顺带修复项。

## 名词

- **数字后缀模块（Numbered-suffix module）**：文件名以 `_<数字>.rs` 结尾的 Rust 模块，如 `space_2.rs`。本规格要清理的对象。
- **纯测试文件（Pure test file）**：路径含 `tests/` 段、文件名 `tests.rs` 或以 `_tests.rs` 结尾的 `.rs` 文件；长度上限 1000 行。
- **文件形状护栏（File-shape guardrails）**：`scripts/check-file-policy`，含分层文件长度、单行宽度、数字后缀禁令三部分。
- **基线（Baseline）**：记录存量违规的文件清单，语义只许收缩。

## 拆票计划

1. **Ticket 01（`scripts/` + `AGENTS.md` + tracker）**：分层文件长度护栏、数字后缀禁令与 61 条基线、`AGENTS.md` 更新、`.scratch/numbered-modules-cleanup/` 落盘。
2. **Ticket 02（`crates/spool-daemon` 测试夹具）**：`support/helpers_2/_3/_4.rs`（3 个文件）按职责重切，去掉 glob 重导出。
3. **Ticket 03（测试分块第一批）**：`commands`、`control`、`display`、`drag`、`floating`、`focus`、`fullscreen` 共 21 个分块文件（7+3+3+4+2+1+1）。
4. **Ticket 04（测试分块第二批）**：`handle`、`hover`、`maximize`、`membership`、`park`、`reconcile`、`rules` 共 19 个分块文件（3+1+5+1+3+2+4）。
5. **Ticket 05（测试分块第三批）**：`space`、`standin`、`transition`、`writes` 共 18 个分块文件（6+1+8+3）；完成后数字后缀基线清空。

## 不做

- 不改 `EngineHost` 的生产侧结构（`crates/spool-daemon/src/engine_host/` 下的语义文件名已经是目标形态）。
- 不重写任何测试体逻辑；只移动、改名、调整可见性与 `super::` 深度。
- 不改单行 120 字符护栏、不改 clippy 规则。
- 不跑真机测试；本规格的验收全部由 `./scripts/check`、`cargo test -p spool-daemon` 与护栏自测承载。

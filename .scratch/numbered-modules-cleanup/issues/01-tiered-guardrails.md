# 01 — `scripts/`：分层文件长度护栏、禁新增数字后缀模块、`AGENTS.md` 与 tracker

Status: resolved
Blocked by: none
Requires: none

Type: task

## 目标

给数字后缀清理立好机械护栏，并让文档与实际结构对齐：

1. 文件长度按文件类型分层：**生产 `.rs` ≤ 500 行**，**纯测试 `.rs` ≤ 1000 行**。
2. `crates/` 下禁止新增文件名以 `_<数字>.rs` 结尾的模块；现有 61 个登记进基线，只许减少。
3. `AGENTS.md` 的 Lint 与文件长度章节写明两条规则；修正第 9 行陈旧的「最大文件」描述。
4. `.scratch/numbered-modules-cleanup/` 落盘 spec 与 5 张票。

本票只动护栏、文档与 tracker，**不移动、不重命名任何一个测试文件**（那是 Ticket 02–05）。

## 背景

- 护栏原本内联在 `scripts/check` 的 `check_file_lengths` / `check_line_widths` 里，两段 while 循环直写在脚本中，无法单独测试。
- `scripts/file-length-baseline.txt` 与 `scripts/line-width-baseline.txt` 当前只有注释、没有条目，即所有 Rust 文件都 ≤500 行。
- 全仓 61 个 `_<数字>.rs` 文件全部在 `crates/spool-daemon/src/engine_host/tests/`（58 个测试分块）与其 `support/`（3 个夹具分块：`helpers_2/3/4.rs`；无后缀的 `helpers.rs` 不计入），成因见 spec「问题陈述」。
- `AGENTS.md:9` 仍写「最大的三个文件是 `engine_host/tests.rs`（25,633 行）、`engine_host.rs`（6,653 行）、`layout.rs`（4,008 行）」。这三个路径今天都不成立：`tests.rs` 已变成 127 行的 `tests/mod.rs`，`engine_host.rs` 是 304 行的纯 `mod` 声明文件，`layout.rs` 已拆成 `crates/spool-domain/src/layout/` 目录。
- `AGENTS.md:20` 的 serena 示例还指向 `crates/spool-domain/src/layout.rs` 与已改名的 `apply_settled_preview`。

## 修复

- `scripts/check-file-policy`（新文件，POSIX shell）：三段校验
  - `check_file_lengths`：按路径判分层——`*/tests/*`、`*/tests.rs`、`*_tests.rs` 走 1000 行，其余走 500 行；基线仍只许收缩。
  - `check_line_widths`：原样保留 120 字符护栏与 `scripts/line-width-baseline.txt` 语义。
  - `check_numbered_modules`：`_[0-9]+\.rs$` 命中且不在 `scripts/numbered-module-baseline.txt` 即 FAIL；基线条目对应文件已删则打印 NOTE。
- `scripts/check`：把内联的 `check_file_lengths` / `check_line_widths` 两个函数与它们的调用替换为一行 `./scripts/check-file-policy "$repo_root"`，其余步骤不动。
- `scripts/numbered-module-baseline.txt`（新文件）：注释说明只许减少，随后按 `find | sort` 顺序登记 61 条完整路径。
- `scripts/test-file-policy`（新文件，放在 `scripts/` 下而不是新增 Python runner）：用 `mktemp -d` 建临时树，逐条验证
  - 501 行生产文件 FAIL、500 行生产文件 PASS；
  - 1001 行 `tests/` 文件 FAIL、900–1000 行 PASS（`tests/` 段、`tests.rs`、`_tests.rs` 三种路径各覆盖）；
  - 新 `alpha_2.rs` FAIL，登记进基线后 PASS，删掉文件后打印 NOTE 且不 FAIL；
  - 基线文件超过记录值 FAIL、缩小打印 NOTE；
  - 121 字符行 FAIL。
- `AGENTS.md`：第 9 行改成按目录描述当前规模（`crates/` 680 个 `.rs`、143,982 行；最大单文件 `crates/spool-daemon/src/engine_host/standins/space.rs` 499 行；`crates/spool-daemon/src/engine_host/tests/` 95 个文件 34,598 行）；第 20 行的 serena 示例更新到 `apply_settled_preview_with_transitions` 与 `crates/spool-domain/src/layout/settled/pass.rs:32`；Lint 与文件长度章节写入分层上限、数字后缀禁令与基线位置。

## 测试范围

```shell
./scripts/test-file-policy
./scripts/check-file-policy .
./scripts/check          # 全绿，日志写 /tmp/143-t01-verify.log
```

覆盖：

- 护栏自测 11 条全 PASS（见上）。
- 真实仓库上 `./scripts/check-file-policy .` 退出码 0，无 FAIL；61 个数字后缀文件全部在基线内。
- `./scripts/check` 全绿（含 `cargo fmt --check`、clippy、workspace 边界、账本、IPC schema、文档契约与 runner 契约）。日志写 `/tmp/143-t01-verify.log`。
- `scripts/test-file-policy` 失败时逐条列出 `FAIL: <说明>: <实际输出>`，不静默跳过。

## 真机验收

本票只改护栏脚本、基线文件与文档，不改任何产品运行时行为，不登记真机项。

## 验收

- [x] `scripts/check` 通过 `scripts/check-file-policy` 实现生产 500 行 / 纯测试 1000 行分层校验
- [x] `scripts/test-file-policy` 覆盖并锁定分层上限：501 行生产 FAIL、500 行生产 PASS、1001 行测试 FAIL、1000 行测试 PASS
- [x] `scripts/check-file-policy` 实现禁新增 `_[0-9]+\.rs` 校验，新文件不在基线即 FAIL
- [x] `scripts/numbered-module-baseline.txt` 登记现有 61 个文件，带只许减少的注释，条目对应文件已删时打印 NOTE
- [x] `scripts/test-file-policy` 用摘除的 `alpha_2.rs` 验证「新数字后缀 FAIL / 登记后 PASS / 删除后 NOTE」
- [x] `AGENTS.md` Lint 与文件长度章节写明生产 500 行、纯测试 1000 行、禁止新增 `_<数字>.rs`
- [x] `AGENTS.md:9` 的陈旧数字与路径已按当前结构重写
- [x] `.scratch/numbered-modules-cleanup/` 落盘 spec 与 01–05 五张票
- [x] `./scripts/check` 全绿，日志 `/tmp/143-t01-verify.log`

## Answer

已实现，三项护栏与文档全部落地，未移动任何测试文件。

**分层文件长度护栏。** 内联在 `scripts/check:11-68` 的 `check_file_lengths` / `check_line_widths` 两段 while 循环抽成独立脚本 `scripts/check-file-policy`（POSIX sh，可执行，接受可选 repo-root 参数），`scripts/check` 只保留 `./scripts/check-file-policy "$repo_root"` 与 `./scripts/test-file-policy` 两行调用，护栏自测因此每次门禁都跟着跑（实测自测 1.7 秒、单次策略检查 7.9 秒）。`is_test_file()` 按路径判定纯测试文件：匹配 `*/tests/*`、`*/tests.rs`、`*_tests.rs` 三种形状；命中走 1000 行上限，其余走 500 行。基线 `scripts/file-length-baseline.txt` 与 `scripts/line-width-baseline.txt` 的语义未变（只许收缩，超过 FAIL，缩小打印 NOTE）。

**禁新增数字后缀模块。** `check_numbered_modules` 用 `grep -Eq '_[0-9]+\.rs$'` 扫 `crates/` 下所有 `.rs`；不在 `scripts/numbered-module-baseline.txt` 即 FAIL 并给出改名建议。基线 61 条完整路径（按 `find | sort` 顺序）加 6 行注释，注明只许减少；余额对应文件已删除时打印 `NOTE: numbered-module baseline entry for missing file: …`，不 FAIL。

**护栏自测。** `scripts/test-file-policy` 用 `mktemp -d` 建临时树，11 条断言全 PASS：501 行生产 FAIL、500 行生产 PASS、900–1000 行测试 PASS（`tests/` 段、`tests.rs`、`_tests.rs` 三种路径）、1001 行测试 FAIL、新 `alpha_2.rs` FAIL、登记后 PASS、基线条目文件消失打印 NOTE 且不 FAIL、基线上限 PASS、超基线 FAIL、缩小打印 NOTE、121 字符行 FAIL。踩过一个坑并修正：最初拿 `crates/sample/src/exactly_500.rs` 当 500 行样本，被数字后缀禁令误捕（名字含 `_500`），改名 `boundary.rs`。

**真实仓库抽查。** 放进一个 `crates/spool-daemon/src/probe_2.rs` 后 `./scripts/check-file-policy .` 退出码 1 并打印 `FAIL: crates/spool-daemon/src/probe_2.rs is a numbered-suffix module (probe_2.rs)`；删掉后恢复退出码 0。在 `crates/spool-daemon/src/engine_host/tests/probe_long_tests.rs` 写 700 行后退出码 0（测试档放行 501–1000 行）；删掉后再次退出码 0。

**`AGENTS.md`。** 第 9 行不再点名三个已不存在的文件，改成目录规模事实：`crates/` 680 个 `.rs`、143,982 行，最大单文件 `crates/spool-daemon/src/engine_host/standins/space.rs` 499 行，`crates/spool-daemon/src/engine_host/tests/` 95 个文件、34,598 行，`crates/spool-daemon/src/engine_host` 子树 158 个文件、49,439 行。第 20 行 serena 示例的「17 万行 Rust」改为「14.5 万行」，示例函数改为 `apply_settled_preview_with_transitions`，调用方指针改为 `crates/spool-domain/src/layout/settled/pass.rs:32`。「Lint 与文件长度」章节改成三层列表（生产 500 / 纯测试 1000 / 行宽 120，含路径判定说明）加「禁止新增数字后缀模块」段（61 个存量、只许减少、自测脚本指针），末行改为「文件长度、行宽与数字后缀模块以基线为准、只许收缩」。

**tracker。** 落盘 `.scratch/numbered-modules-cleanup/spec.md`（问题陈述 4 条、解决方案 4 层、用户故事 4 条、实现决策 7 条、名词、拆票计划、不做）与 `issues/01`–`05`。Ticket 03–05 按 18 个主题列出每个用例的目标文件映射（共 58 个测试分块、61 个数字后缀文件全覆盖）。

**验证。** `./scripts/test-file-policy` 11/11 PASS；`./scripts/check-file-policy .` 退出码 0；`./scripts/check` 退出码 0，日志 `/tmp/143-t01-verify.log`（含 `cargo fmt --check`、`cargo clippy --workspace --all-targets -D warnings`、`workspace checks passed`、`document contracts passed`、`14 hook test(s) passed`）。

**未做。** 未跑真机（本票不改运行时行为）；未改动 120 字符行宽阈值；未移动任何 `crates/spool-daemon/src/engine_host/tests/` 下的测试文件。

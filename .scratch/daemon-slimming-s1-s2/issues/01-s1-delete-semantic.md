# 01: S1 删除死 semantic 模块

Status: ready-for-agent
Blocked by: none
Requires: none

**需要构建：** 删除 `crates/slat-daemon/src/semantic/` 整个目录及 `crates/slat-daemon/src/lib.rs` 的 `mod semantic;`。若删除测试身份，按 `docs/agents/issue-tracker.md` 更新 `.scratch/rust-core-rewrite/test-ledger.toml`，指向现有 core/engine 测试作为替代 evidence。不改 S2 及 S3+ 的文件。

- [ ] `test ! -d crates/slat-daemon/src/semantic && echo semantic-removed` → 输出 `semantic-removed`
- [ ] `rg -n '^mod semantic;' crates/slat-daemon/src/lib.rs` → 无输出
- [ ] `rg -n 'crate::semantic|semantic::' crates/slat-daemon/src`（排除刚删除的 semantic 目录）→ 无生产引用
- [ ] `cargo test --workspace` → 全部 `test result: ok`，退出 0
- [ ] `./scripts/check` → 退出 0
- [ ] 每票独立提交，提交信息标注 `S1`；不修改实现范围外文件

## Answer

（实现完成后填写实际命令输出与提交号）

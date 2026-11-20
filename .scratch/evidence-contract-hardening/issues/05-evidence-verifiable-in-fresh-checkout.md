# 05: 证据在全新检出里可校验

Status: ready-for-agent

Blocked by: none

Requires: none

Evidence: .scratch/evidence-contract-hardening/evidence.json

**需要构建：** 一个全新的检出（fresh checkout）在不手工拷贝任何本机产物的前提下，能对已记录的真机证据跑通文档契约检查，并且失败时能说清缺什么。

**为什么：** 真机运行的 manifest 落在 `.build/real-machine-regression/` 下，而该目录被 gitignore。结果"证据可校验"依赖产出它的那台机器上残留的目录：这次为了让检查在集成分支和 `main` 上通过，我从产出它的 worktree 手工复制了两次 manifest 目录。换一台机器或换一个人 clone，同样的提交会因为读不到 manifest 而变红。这是一个会让后来者误判"仓库坏了"的假失败。

实现前必须先在两个方向里选一个，并把选择写进票据 Answer：

1. 把 manifest 纳入版本控制（体积换可复现）；
2. 让判定以证据文件为准，不再依赖本机 manifest 交叉校验（放弃一部分防篡改能力）。

**禁止**用证据文件反向生成 manifest 来"补上"缺失的文件——那等于伪造证据，比假失败严重得多。

- [ ] 全新 clone、不手工拷贝任何 `.build` 产物，文档契约检查给出正确结论
- [ ] 缺少真机证据时的失败信息指出缺的是哪一次运行、该跑什么命令
- [ ] 实现方向（提交 manifest 或改为以证据文件为准）在票据 Answer 中说明理由与代价
- [ ] 不存在从证据文件反向生成 manifest 的代码路径

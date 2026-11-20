# 08: 关闭 known-spaces-deepening 的 01–05

Status: ready-for-agent

Blocked by: 02 - 契约准入按内容判定

Requires: none

Evidence: .scratch/known-spaces-deepening/evidence.json

**需要构建：** `known-spaces-deepening` 的六张 ticket 全部处于 `resolved`，每张都声明自己的 `Evidence:`，并且文档契约检查仍然通过。

**为什么：** 这五张 ticket 的代码已经完成并合入 `main`，测试与真机证据覆盖了它们，但它们缺少 `Evidence:` 行，而"resolved 必须有恰好一个 `Evidence:` 路径"是机械要求，于是它们只能停在 `claimed`。根因是票据撰写时漏了字段，不是契约本身禁止——同一仓库里 `engine-loop` 的 01 号票同样 `Requires: none` 却带 `Evidence:`，因此可以 resolved。

本票**必须**等 02 完成后再做：允许改动的范围由 02 的判定定案，否则会出现"实现按路径放行、文档说不行"的自相矛盾。选择哪条合法路径（把 `Evidence:` 补进票据、还是另做一次 runtime 提交把它们纳入）由实施者按 02 定案后的规则决定，并在 Answer 中说明依据的是哪一条规则。

- [ ] 01–05 各自的 `Evidence:` 指向 `.scratch/known-spaces-deepening/evidence.json`，`Status:` 为 `resolved`
- [ ] 六张 ticket 的验收框全部勾选，且各自有 `## Answer`
- [ ] 文档契约检查通过，未出现"resolved 缺 Evidence"或"resolved 有未勾选项"的报错
- [ ] 提交信息或 Answer 写明依据的是哪一条准入规则
- [ ] 未修改任何产品代码、未重跑真机（若某条路径确实要求重跑，则本票改为说明该结论并另开票，不擅自重跑）

# 07a1: 把 legacy desired/write 语义迁入 core/desired 并启用 write_desired

Status: ready-for-agent
Blocked by: 06 platform-api 拆分与实现包改名
Requires: none

**需要构建：** 把旧 layout pass 仍在负责的 desired/write 语义（floating、maximize、slot profile/ratio、rules、space rebuild、park-cover 写入序列）迁入 core/desired 派生路径，使 Engine 派生出的 DesiredState 覆盖 live daemon 全部受管场景；在保留旧 WindowWriting 适配层的前提下启用 `write_desired=true`，live tick 通过 Engine converge 发出写入，行为与既有测试身份不变。

- [ ] core/desired 派生覆盖 floating / maximize / profiles / rules / space rebuild / park-cover 全部 live 写入序列。
- [ ] live daemon 启用 `write_desired=true`，写入经 Engine converge；旧 layout pass 写路径不再与 Engine 写双发。
- [ ] 行为与改造前一致；既有测试身份保留，新增假时间收敛/写入测试。
- [ ] 相关 workspace 守卫、测试台账与全量测试通过。

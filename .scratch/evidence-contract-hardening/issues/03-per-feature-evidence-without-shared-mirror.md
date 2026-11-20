# 03: 每个 feature 自己的 evidence，取消共享滚动镜像

Status: ready-for-agent

Blocked by: 02 - 契约准入按内容判定

Requires: none

Evidence: .scratch/evidence-contract-hardening/evidence.json

**需要构建：** 一个 feature 收尾时只刷新自己的证据文件，完全不触碰其他 feature 的文件；每张需要真机证据的票据指向自己 feature 的证据，而不是全体共用的一份。

**为什么：** 现在有 9 张已 resolved 票据（`container-commands-hardening` 的 01–06 与 `container-commands` 的 05–07）都把 `Evidence:` 指向同一个 `.scratch/container-commands-hardening/evidence.json`，而该文件的 `runtime_commit` 必须等于 runbook 记录的当前 runtime commit。于是任何人刷新自己的证据，都必须顺手改写这个与本次工作无关的旧文件；这不只是麻烦，而是让一次 Known Spaces 收尾必须去改另一个已关闭 feature 的证据。守卫里那份 9 条路径的硬编码元组是同一个问题的另一半。

- [ ] 每张已 resolved 的旧票据指向自己 feature 的证据文件，不再是共享镜像
- [ ] 守卫里 9 条路径的硬编码元组与共享镜像路径常量消失
- [ ] 刷新一个 feature 的证据不会改动任何其他 feature 的文件，且文档契约检查仍能校验每条证据
- [ ] 一次收尾提交的 diff 只包含本 feature 的票据、本 feature 的证据与 runbook 的当前证据小节

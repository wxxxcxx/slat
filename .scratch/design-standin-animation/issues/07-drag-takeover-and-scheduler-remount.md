# 07: 拖拽接管进行中的过渡（follow/transition 双时钟共存）+ 拖拽路径挂载统一调度器

**需要构建：** 动画进行中用户抓住 Split Handle：被拖 Split 级联集合内的 transition timeline 移交 follow 模式（1:1 跟手，无 tween），手势落点按既有落地收敛；级联外仍在动画的窗口继续走完（Q9 裁决默认）。同一 Space 上 follow 与 transition 两种时钟并存且互不干扰。同时完成唯一的名义迁移：ADR-0040 拖拽替身的呈现调用（cover/follow/withdraw）改挂统一调度器——行为等价重构，票 01-08 全部确定性断言与 `RM-INPUT-002` 契约原样成立。

**阻塞于：** 02（调度器）、03（retarget 语义）；owner Q9 裁决（级联外窗口继续与否）。

**Status:** needs-info

- [ ] 动画中 MouseDown 把手：级联内窗口 transition → follow 移交，每 tick present 零窗口写（ADR-0040 语义不变）
- [ ] 级联外动画窗口继续走完或取消（按 Q9 裁决），与手势无几何干扰
- [ ] MouseUp：落位收敛到最新目标；拖拽前未完成的 transition 不重复落位
- [ ] 拖拽路径挂载统一调度器：票 01-08 既有测试全绿（行为等价证明），`RM-INPUT-002` 断言不变
- [ ] 手势取消路径（Space 离开/应用终止/daemon 停止）对被移交窗口恢复动画前 rect（票 07 修订语义）

# 04: 其余离散命令入口并入统一层（insert / ratio / Slot Drag 落点 / Slot Profile）

**需要构建：** 除键盘交换外的全部离散命令路径获得与 02 相同的过渡观感：`spool layout insert` 与 alt+shift+Home/End、ratio 快捷键 alt+0/=/-、Slot Drag 有效落点（MouseUp swap）、Slot Profile 切换/reset。各入口的差异只在触发源与 changed 集合的规模；共享 02 的 timeline 与落位机制，03 的 retarget 对它们同样生效。Slot Drag 拖拽期的 hover 高亮预览维持现状（backdrop outline，ADR-0040 开放问题 4 的边界不变）。

**阻塞于：** 02（机制贯通）；03 建议（retarget 已存在时本票自然继承，非硬阻塞——03 未完成时本票不得引入与 03 冲突的临时语义）。

**Status:** needs-info

- [ ] 四类入口各自：changed 集合先 present 后 park、补间、两段式落位、先写后撤（确定性测试同 02 形态）
- [ ] ratio 快捷键与 `layout profile set` 的 persist 行为不变（落位后持久化时序与现状一致）
- [ ] Slot Drag 落点：拖拽期零替身跟随（仅 hover 高亮），落点 transition 平滑滑入新槽位
- [ ] 整 Space 重排（profile 切换）多窗口同时动画；Q4 裁决（stagger 与否）落实
- [ ] 关闭动画配置时四类入口全部回到 instant 写（与 02 同一开关）

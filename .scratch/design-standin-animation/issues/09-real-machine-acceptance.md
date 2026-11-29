# 09: 真机验收与量化（平滑、retarget 无回弹、跟手不受损、性能基线）

**需要构建：** 统一层全部入口在真机上的量化验收：60Hz CGWindow bounds 采样的平滑口径（单调趋向、一步到位、无裸露）、retarget 无回弹、动画中拖把手跟手不受损（`RM-INPUT-002` 契约复测）、关闭动画的回退行为；性能按 `docs/agents/performance-profiling.md` 记录 Spool profile、daemon CPU、停止 daemon 后 WindowServer 基线。全部真机项 `待人工验收`，探针入口按 desktop-disruptive 锁串行；证据落 `.scratch/design-standin-animation/`（evidence JSON 契约）。

**阻塞于：** 02–08 全部。

**Status:** needs-info

**Requires:** real-machine（desktop-disruptive 锁串行；外部 daemon 必须先退出）

- [ ] 键盘交换 / profile 切换 / Slot Drag 落点 / reconcile 重排：bounds 序列单调趋向目标（无回退、无 >1 tick 停滞台阶）、真实窗口全程屏外锚点、落位一步到位（origin 1pt / size 2pt 容差）
- [ ] 连按两次交换：轨迹无向第一目标的完整回退段
- [ ] 动画中切 Space / 显示器变化中断：正在运行的 transition 被中断后无残留（无桌面裸露、无中间帧卡死），落位正确（最新目标一步到位；目标确实不可得时才回到动画前 rect；`AXWindows` 已看不到的窗口经屏外定位器落位）；全屏 Space 上的 transition 不被误中断
- [ ] 动画中拖把手：把手跟随无 >1 tick 滞后；`RM-INPUT-002` 一次落地契约复测通过
- [ ] 动画中拖把手接管（票 07）：接管后级联窗口与指针 1:1 跟手、无 follow 与 timeline 双重过渡（拖拽进行中的布局命令也不另起 timeline）；级联外动画窗口继续走完且与手势无几何干扰；手势取消（切 Space / 应用终止 / daemon 停止）后被接管窗口按最新目标一步到位、无残留与桌面裸露；proxy 窗口保持停放与覆盖
- [ ] 全程与撤离帧无桌面裸露 / 全空白（ADR-0021 真机表达）
- [ ] 默认配置下平铺入口无 app 侧插值（无替身与真实窗口双重过渡）：真实窗口全程屏外锚点，只有替身轨迹；`windowFrameAnimation` 开关前后平铺行为不变（该键只影响 Floating Move）
- [ ] 关闭动画配置：全部入口回到 instant 写的真机抽查
- [ ] 性能三件套（Spool profile / daemon CPU / WindowServer 基线）齐备并归档

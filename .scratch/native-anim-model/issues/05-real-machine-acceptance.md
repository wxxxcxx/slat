# 05: 真机验收与量化（双路径观感、对账豁免、拖拽移除、性能基线）

**需要构建：** 新模型全部入口在真机上的量化验收：60Hz CGWindow bounds 采样口径——直写路径可见系统 tween（中间帧来自应用自身，spool 零逐帧参与）、park 路径替身飞行平滑且同步缩放、端点替换无跳变；对账豁免的真实性（tween 在飞期间零 mismatch 重写、豁免到期后残差收敛）；拖拽移除后的把手行为与 `RM-INPUT-002` 一次落地契约复测；关闭动画配置全入口 instant；retarget 无回弹；无桌面裸露。性能按 `docs/agents/performance-profiling.md` 记录 Spool profile、daemon CPU、停止 daemon 后 WindowServer 基线。全部真机项 `待人工验收`，探针入口按 desktop-disruptive 锁串行；证据落 `.scratch/native-anim-model/`（evidence JSON 契约）。

**阻塞于：** 01–04 全部。

**Status:** ready-for-human

**Requires:** real-machine（desktop-disruptive 锁串行；外部 daemon 必须先退出）

- [ ] park 编排路径：交换 / Slot Profile / insert / ratio / Manual Reconcile——替身 bounds 序列单调趋向目标、origin+size 同步缩放可见、端点替换一步到位（origin 1pt / size 2pt 容差）、全程无桌面裸露
- [ ] 直写路径：关闭单窗 / 最小化 / 隐藏 App——幸存窗口系统 tween 可见（60Hz 中间帧存在）、spool 零重写（tween 在飞期间 0 次 mismatch 重写诊断）、settle 后 frame 等于目标
- [ ] 组合写残差：Chrome / Ghostty 直写后位置残差在豁免到期 + 有界重试内收敛到目标（origin 1pt）；残差过程有诊断、无静默
- [ ] retarget 无回弹：动画中连按第二次交换 / 动画中再关一个窗口——轨迹朝最新目标，无向第一目标的完整回退段
- [ ] 拖拽移除：拖把手期间窗口不跟随（零替身 zero 写）、把手跟手不受损、松手后级联动画落位；`RM-INPUT-002` 一次落地契约复测 PASS
- [ ] 关闭动画配置：两路径全部入口 instant 抽查（无替身、无系统 tween、一步写入）
- [ ] 性能三件套（Spool profile / daemon CPU / WindowServer 基线）齐备并归档

## Comments

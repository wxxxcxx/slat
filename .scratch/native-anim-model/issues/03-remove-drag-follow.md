# 03: 移除拖拽逐 tick 跟随（修订 ADR-0040）

**需要构建：** 用户拖动 Split Handle 时，受影响窗口不再有替身逐 tick 跟随：拖拽期间只更新 domain ratio、把手 overlay 与 Focus Backdrop（ADR-0014 原型行为），零真实窗口写、零替身写；松手后的布局变更按双路径呈现（让位窗口 park 编排飞行、补位窗口直写系统补间）。`take_over_for_follow`/`FollowTakeover` 接管 seam、手势期的替身 follow present 全部退役；「动画中拖把手接管」语义随之消失——动画中拖把手改为把手 overlay 即时反馈 + 松手后动画落位。`RM-INPUT-002` 一次落地契约不变（真实窗口 mouse-up 一次写入；替身 present 不再存在故无断言负担）。

**阻塞于：** 01（松手后的呈现走 park 编排路径；01 未合入时松手只能回 instant 写，不是本票的交付行为）。

**Status:** ready-for-agent

**Requires:** none

- [x] 拖拽期零写：手势中真实窗口零几何变化、替身零 present（确定性测试断言把手拖拽 tick 序列只触达 ratio/overlay/backdrop）
- [x] 松手后双路径：级联 changed 窗口按让位判据分流（相交 → park 编排飞行；不相交 → 直写）；取消路径（Space 离开、显示器变更、应用终止）零写入、不回滚已生效比例（ADR-0022 语义不变）**〔标注 2026-12-03：本条「相交 → park / 不相交 → 直写」的分流判据已被 ADR-0044 的 2026-12-03 Amendment（item #138 e1427）修订取代——现行谓词为「放得下（容纳性）+ 替身身份」；取消路径零写入、不回滚的裁决不变。〕**
- [x] `take_over_for_follow`/`FollowTakeover` 与 drag-cover 手势替身退役；ADR-0040 的停放原语论证与两段式落位由 park 编排路径继续承载（行为迁移，不删原语）
- [x] aspect-drift `ResizeRequest` 抑制范围收窄：手势期不再有替身覆盖，停车联动抑制只对「AppKit 动画在飞」窗口生效（01/02 的豁免集合）
- [ ] 真机验收（拖把手无跟随、松手后级联动画、把手跟手不受损、`RM-INPUT-002` 复测）登记为待人工验收（真机项在 05 统一执行）

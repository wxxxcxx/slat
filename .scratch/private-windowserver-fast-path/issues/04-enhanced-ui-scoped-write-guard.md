# 04: 给窗口写入增加 AXEnhancedUserInterface 作用域保护

**需要构建：** 当 Spool 移动或缩放一个可能启用 enhanced UI 的应用窗口时，系统能力层在写入前临时关闭该应用的 enhanced UI，完成 frame 操作后恢复原值；无论成功、失败还是取消，目标应用都不会被永久改变，用户看到更少的动画和重复重试。

**阻塞于：** 03 - 用 WindowServer frame 验证 place 写入

**状态：** ready-for-agent

- [ ] 读取应用级 `AXEnhancedUserInterface`；原值为 false 时不执行无意义写入。
- [ ] 原值为 true 时写入 false，并通过 readback 判断是否生效。
- [ ] setter 返回 not implemented 但 readback 已变化时，按 readback 继续写入流程。
- [ ] 属性不可读、不支持或写入后 readback 未变化时，frame 写入继续，不让该属性成为硬依赖。
- [ ] 所有成功、抛错和取消路径都恢复原值，并在恢复后再次 readback。
- [ ] 同一 pid 的窗口写入按应用串行化，两个窗口不会看到交错的 enhanced UI 状态。
- [ ] Core 仍只看到 `WindowWriting` 的语义，不接触 enhanced UI 名称或原值。
- [ ] 测试覆盖可用、不支持、setter 报错但生效、恢复失败和并发串行化。
- [ ] 现有测试套件全绿，且不删除测试来换取绿灯。

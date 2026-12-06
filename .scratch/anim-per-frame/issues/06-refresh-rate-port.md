# 06: 读屏幕刷新率的只读端口（让逐帧动画的帧率上限不再是 loopHz）

**需要构建：** 逐帧动画的帧率档位上限来自「该窗口所在显示器的实际刷新率」，不再是固定 60Hz：120Hz 屏幕上动画能升到 120，读不到时回退 loopHz。

**阻塞于：** 无（与票 02 的分支文件不重叠；票 02 合入后的 rebase 里会把这门端口接进 `FrameAnimationSpec` 的夹取逻辑）

**状态：** ready-for-agent

**依据：** ADR-0046 §2（「上限取屏幕刷新率」）；票 02 评审登记的偏差 `/tmp/handoff-152-t2.md`

- [ ] `WindowReading` 端口新增可选默认方法读「显示器刷新率」（默认实现返回 `None`，端口层不得依赖平台类型），平台实现用 `CGDisplayCopyDisplayMode` 取该显示器的 `refreshRate`
- [ ] 读不到的路径明确：`None` 时调用方回退 loopHz；非正数、异常大值（>240）也按 `None` 处理
- [ ] 单元测试：端口默认实现在假实现下返回 `None`；平台映射把 0/负数/超范围过滤为 `None`；夹取逻辑（30–120）在 60/90/120/None 四个输入下的结果
- [ ] 不做接线（票 02 的分支里已有 `FrameAnimationSpec` 夹取逻辑，接进它在票 02 的 rebase 步骤内完成）；本票只加端口与纯函数
- [ ] `cargo test -p spool-domain -p spool-platform` 全绿，`./scripts/check` 绿；未修改 `crates/spool-daemon`、`crates/spool-cli`、`docs/`、`GLOSSARY.md`、`.scratch/anim-per-frame/spec.md`

# 01: 输入形状能力 seam 与窗口局部坐标

Status: ready-for-agent
Blocked by: 外部前置 EXT — `.scratch/backdrop-states/issues/02–04` 合入集成分支（本票与其无文件重叠，可并行开发；合入顺序仍在其后）
Requires: none

**需要构建：** `spool-platform` 内部有一层可复用的输入形状能力：探测并封装 `SLSSetWindowEventShape` 与 region 的构造、并集与释放；把一个窗口的「可交互区域」设置为任意矩形并集，空并集就是整窗穿透。平台内部同时提供纯函数，把 engine 的全局左上矩形转换成 overlay 窗口局部左上矩形，并把可交互把手矩形合并成形状输入。能力缺失时返回 `Unsupported` 并留下诊断，不影响其他平台能力。

- [ ] 私有符号通过 dlsym 一次性探测并缓存：`SLSSetWindowEventShape`（或 `CGSSetWindowEventShape` 同地址别名）、`CGSNewRegionWithRect`、`CGSUnionRegionWithRect` 与 region 释放；任一缺失返回 `Unsupported`，不 panic、不影响 SkyLight 其他读取能力。
- [ ] 用自有小窗口做能力自检：先确认窗口是命中目标，再设置空形状并确认 `NSWindow.windowNumber(at:belowWindowWithWindowNumber:)` 返回下面的窗口；必须使用不透明小窗口，避免透明窗口被命中测试跳过造成假阳性。
- [ ] 形状语义有确定性覆盖：空形状整窗穿透；并集内命中、并集外穿透；不相交、重叠与多个矩形均符合并集；`setFrame`、`orderOut`/`orderFront`、contentView/layer 变化不会重置形状；region 在设置后立即释放仍生效；连续更新无泄漏或过度释放。
- [ ] 纯函数 `window_local_rect(engine_rect, display_frame)` 产出窗口局部、左上原点、points、`y` 向下的矩形；engine 全局矩形只做 `display.frame.origin` 平移，不做 y 翻转；覆盖主屏/副屏 origin、菜单栏 offset 与 1x/2x（坐标是 points，不按 scale 改变）。
- [ ] 纯函数把可交互把手矩形构造成形状输入：空列表得到空形状；保留每个矩形的精确边界，不做膨胀；重叠/大量矩形去重后仍等于并集；另有独立的 AppKit 左下原点转换供 layer 使用。
- [ ] 能力失败与自检结果通过 `com.spool` 的 `desktop` 诊断类别记录，包含缺失符号与自检结论；成功结果也只在首次探测时记录一次。
- [ ] 私有符号与 `unsafe` 只出现在 `spool-platform`；新模块保持 `pub(crate)`，若引入 `pub` item 则在同一提交更新 `scripts/check-workspace` 的 allowlist / façade；`./scripts/check` 通过。
- [ ] 不改变任何现有 overlay 行为：不创建全屏窗口，不迁移 presenter，不修改 daemon 调用点。能力缺失按 D4 fail closed：只返回 `Unsupported` 并记录诊断，不实现第二套 presenter。

**测试范围：** `cargo test -p spool-platform`（纯函数、符号探测、形状自检）；`./scripts/check`。真实穿透仍由 06 的 `RM-INPUT-003` 负责，本票只提供可执行的 probe 入口。

**不做什么：** 不做每 Space overlay、不做 handle 迁移、不做绘制、不做光标逻辑、不做 Space 生命周期；不决定能力缺失时是 fail closed 还是保留旧 presenter。

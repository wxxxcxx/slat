# 04: 关闭带保存面板的窗口会触发多轮对账和几何回声

Status: needs-info

Blocked by: none

Requires: macos-27, accessibility, screen-recording

Type: bug

## 症状

2026-11-19 21:56 关闭 TextEdit 后，Chrome 与 Orca 的位置连续变化，肉眼看起来像交换了多次。

## 已观察事实

- WindowServer 于 `21:56:18.208` 创建 TextEdit 保存面板 `166648`，于 `21:56:20.748` 移除该面板，并于 `21:56:21.018` 移除 TextEdit 主窗口 `166541`。
- Spool 于 `21:56:20.953` 报告 `window in tree is no longer open: 166648`。
- `21:56:18.956` 至 `21:56:31.207` 之间发生 7 次 reconcile，reason 包括 `SessionWindowSetChanged`、`ApplicationActivated`、`WindowVanished` 与 `WindowMoved,WindowResized`。
- Chrome `156772` 与 Orca `79956` 各出现一次 `window write refused`。
- `21:56:26.378` 的 `WindowMoved,WindowResized` 紧随 Spool 写入，疑似普通布局写入产生的几何回声。

## 假设

窗口关闭包含保存面板与主窗口两个阶段，AX、Session Window Set 轮询和 ApplicationActivated 分别提交事实；普通布局写入自己产生的 `WindowMoved` / `WindowResized` 又触发额外 reconcile。当前代码只在 interactive layout 写入后安装 geometry echo suppression，普通 settled layout 没有同等抑制。

## 验收边界

- [ ] 使用三个受管窗口和一个临时 modal sheet 构造真实 macOS 关闭场景。
- [ ] 关闭 sheet 与主窗口只产生一次成员收敛，未关闭窗口不因同一关闭动作被重复写入。
- [ ] 普通布局写入自身产生的几何事实不触发无意义的后续 reconcile。
- [ ] 保留结构化日志，能区分关闭阶段、成员变化、写入批次和 geometry echo 来源。

## 待补信息

该问题尚未再次复现。不要在缺少新日志或可重复真实机场景时按假设直接修改 runtime。

## Comments

- 2026-11-19：首次从 `/tmp/spool-daemon.log` 与统一日志定位；日志重放信号为 7 次 reconcile、Chrome/Orca 两个窗口 write refused。用户要求先记录，不做修改。

# 2026-11 这一轮的审核与实现报告（存档）

第二任协调者从 `/tmp` 收进来的全部报告。**这些是当时的一次性产物，原样保存，未做编辑。**
`/tmp` 会被系统清理，所以有价值的证据收进仓库；但它们的 `文件:行` 引用可能已随代码演进失效，
**引用前先核对当前代码**。

## 实现者报告（`report-*`）

| 文件 | 内容 |
| :--- | :--- |
| `report-diagnose-d4.md` | D4 根因诊断：`WindowEnumerator` 的尺寸过滤被 `if let` 短路，无 AX 句柄的小窗口绕过 50×50 下限 |
| `report-fix-d4-a.md` / `report-fix-d4-b.md` | D4 修复的 A/B 两份 |
| `report-d4-backfill.md` | D4 回灌（把 B 的 15 条测试与 chokepoint 引入 A） |
| `report-lua-config-cli-a.md` / `report-lua-config-cli-b.md` | L5 `spool config` 四子命令的 A/B |
| `report-l5-backfill.md` | L5 回灌（`bundleSource` 闭包注入 + 严格参数校验） |
| `report-l6-hotkey-a.md` / `report-l6-hotkey-b.md` | L6a 快捷键配置化的 A/B |
| `report-l6b-a.md` / `report-l6b-b.md` | L6b `AppDelegate` 接线（B 在此过程中弄乱了 3 个操作者窗口，已善后） |

## 审核报告（`review-*`）

| 文件 | 裁决 |
| :--- | :--- |
| `review-fix-d4-ab.md` | 保留 A，回灌 B 的测试与 chokepoint |
| `review-l5-ab.md` | B 胜，回灌 A 的 `bundleSource` / 严格参数 / `userConfigPath` |
| `review-l6a-ab.md` | B 胜（`LayoutConfig.default.keyBindings` 空列表 + 单一真相源 + 不可变快照） |
| `review-l6b-ab.md` | A 胜（参数传递优于可空存储属性） |

## 未收入本目录的报告

早期几轮的实现与审核报告（`setOrientation`、切 Space 跳过重绘、`swap` 接线、`layout` 接线、
`DisplayID`、D1–D3 修复、真机测试）已在 `/tmp` 中，**未被收录** —— 那些轮的结论都已经写进
`docs/HANDOVER.md` 第 5 节的裁决表。如果还需要原始报告，那只能追溯 Orca 的 worker transcript。

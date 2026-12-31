# 10: 收尾验收与真机清单

Status: resolved
Blocked by: 09 domain 解散收尾与旧端口退役
Requires: none

**需要构建：** 完成全量确定性验证（workspace 测试、脚本检查、fast/contract/e2e、产品构建），确认 domain 已删、workspace 守卫与测试台账同步；按真机清单登记「待人工验收」（不写通过）：原 7 项（开窗/关窗/切 Space/Maximize/方向导航/浮动切换/拖拽吸附）、回声治理冒烟（拖拽吸附延迟/快速连发命令/视频播放/空闲 CPU）、动画手感对比（替身飞行与打断续飞、替身 fade、toast 生命周期、underlay、overlay affinity、Space 切换）、最小化/全屏退出、浮动窗拖拽、热键吞键/放行、约束受限居中/最小尺寸替身/软约束配置；记录基线与新版切换步骤（先退旧 daemon、同配置文件与桌面状态）；空闲 CPU 用 15s daemon + WindowServer CPU + 停止 daemon 的 WindowServer 基线、3 次取中位，记录基线值与对比结果；evidence 落盘。

- [x] 全量确定性套件与守卫通过；crates/slat-domain 不存在。
- [x] 测试台账每条迁移/删除测试都有去向与替代 evidence。
- [x] 定时器清单 A/B 全勾销，独立定时器/阻塞等待守卫通过。
- [x] 真机项全部登记为待人工验收并附清单与基线/切换步骤；空闲 CPU 基线值已记录（UNVERIFIED，见 evidence 与 baseline-smoke）。
- [x] evidence 文件落盘。


## Answer

- 确定性：`cargo test --workspace`、`./scripts/check`、`./scripts/test-fast`（含 Swift tests）、`./scripts/test-contract`、`./scripts/test-e2e`、`./scripts/build` 全部通过；`crates/slat-domain` 不存在；证据落盘 `.scratch/convergence-engine/evidence.json`。
- 真机：全部项目登记为 `待人工验收`（未写通过），清单、切换步骤与基线说明见 evidence；空闲 CPU 基线如实记录为 `UNVERIFIED`（基线 smoke 的 RM-PERF-003 失败；已知基线失败记为 `baseline-smoke.md`）。
- 说明：ticket 09 仍有旧 `WindowWriting` 包装器链与 legacy 模块归位的残余（已在其 Comments 记录），本票只完成确定性验收与真机登记。


- 2026-12-31 实跑真机 core suite（run `20261231T224847-76660`，commit `75069e64`）：2 PASS / 22 FAIL / 3 BLOCKED，suite 结果 FAIL；AX 通知集合缺失（21 case）与 underlay frame 不一致为基线已知失败，额外 `RM-RULES-003` 报 bundled default loopHz 未生效（targetHz=30，疑似 rejected document loopHz=30 泄漏）；3 个 RULES case 因仅 1 个 user Space BLOCKED。证据写入 `.scratch/convergence-engine/evidence.json`，未写成通过。
- 2027-01-01 修复后复跑真机 core suite（run `20270101T012101-52069`，clean commit `21c28da1`）：18 PASS / 0 FAIL / 9 BLOCKED；剩余 9 项全部因单显示器或仅 1 个 user Space BLOCKED，所有可自动执行 case 通过；修复集中在 AX 窗口通知、underlay/overlay/handle 探针契约、helper 激活与窗口事实序列等待、restore direct write、idle cadence、RECON 新引擎自动收敛语义和 PERF-003 drag 前置。证据已更新 `.scratch/convergence-engine/evidence.json`。

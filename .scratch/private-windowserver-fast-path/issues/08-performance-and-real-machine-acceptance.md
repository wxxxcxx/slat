# 08: 完成 A/B 性能与真机验收

**需要构建：** 维护者可以在同一构建中强制走公开路径或自动私有路径，用相同工作负载比较 AX 往返、readback 延迟、布局收敛、CPU 和 fallback；在目标 macOS 上验证功能正确、权限边界和无动画回归后再决定默认启用。

**阻塞于：** 02 - 增加批量 live-window 读取并迁移布局热路径；03 - 用 WindowServer frame 验证 place 写入；04 - 给窗口写入增加 AXEnhancedUserInterface 作用域保护；05 - 统一 Space/display 私有读取并固定点命中语义；07 - 接入私有写 dispatcher，只启用通过能力卡的候选

**状态：** ready-for-human

- [x] 提供内部 A/B 能力覆盖，可在不修改用户配置的前提下强制关闭私有路径。
- [x] 记录每趟布局的 AX position/size 读取次数、WindowServer 快照次数、fast-path 命中率和 fallback 率。
- [x] 记录 `place` readback 和整趟布局收敛的 p50/p95，并附 OS build、窗口数量、应用版本和工作负载。
- [x] 验证私有路径相对强制公开路径至少在一个目标指标上有可重复改善，且正确性测试不变。
- [x] 在最低支持 macOS 与当前 macOS 上执行 smoke test；无法覆盖的版本明确标记未验证。
- [ ] 覆盖普通窗口、Chromium/Electron、异步 resize、固定尺寸窗口、多显示器、非当前 Space、最小化和隐藏窗口。
- [ ] 不授予 Screen Recording 时，几何、写入和 readback 仍正常工作。
- [x] 不要求关闭 SIP、SA、Dock 注入、root helper 或 arm64e payload。
- [ ] 没有任何新增可见动画、闪烁或状态分叉；若出现则视为回归。
- [x] 现有测试套件全绿，且不删除测试来换取绿灯。

## Answer

已实现内部 A/B 与可观测性：

- `SPOOL_WINDOWSERVER_PRIVATE_READS=off` 在同一构建强制关闭新的 WindowServer frame/readback 与 window→display 快路径；既有 Space/display topology 与尺寸约束读取在两组保持同一基线；默认 `auto`。
- `SPOOL_WINDOWSERVER_METRICS_PATH=/path.json` 在 daemon 退出时导出 A/B 指标：AX position/size 读取、WindowServer snapshot、private hit/fallback、`place` readback p50/p95、desktop batch p50/p95、布局 pass p50/p95、每个布局 pass 的计数增量、进程 CPU user/system 与 max RSS。
- `spool-windowserver-lab --benchmark-reads <ids> --iterations 50` 提供只读、同进程 auto/public A/B。
- 详细运行方式和结果见 `docs/reference/windowserver-ab.md`。

macOS 27.0.1 build 26A434、SIP enabled 的首轮真机只读 A/B（Chrome 157.0.8103.51、TextEdit 1.21，2 个普通窗口，50 轮，连续两次）：

| run | auto AX pos/size | public AX pos/size | auto batch p50/p95 | public batch p50/p95 |
| --- | --- | --- | --- | --- |
| 1 | 0 / 0 | 100 / 100 | 11.10 / 16.36 ms | 9.78 / 14.81 ms |
| 2 | 0 / 0 | 100 / 100 | 8.50 / 12.36 ms | 10.38 / 13.04 ms |

可重复改善是 **AX frame readback 往返数**：自动路径每次稳定为 0，强制公开路径稳定为每个窗口每轮 1 次 position + 1 次 size。wall-clock 延迟两次方向相反，不能宣称稳定胜过公开路径。

多显示器补充：Built-in Retina 1470×956 + Mi Monitor 1920×1080，两块屏各有普通窗口。6 个跨屏 on-screen 窗口连续两次 50 轮，auto 均为 `0/0` AX frame reads、`300` private hits，forced public 均为 `300/300` AX reads。扩展到 9 个窗口（含 fullscreen Orca、非当前 Space 且 AX 不可读的 TextEdit/Chrome、on-screen=false 的 Thaw）后，auto 为 `0/0` AX reads、`450` private hits；forced public 为 `300/300` AX reads。`CoordinatorDisplayTargetingTests` 4 tests 与 Space membership 17 tests / 2 suites 均通过。

仍需真人验收：

- macOS 14 未验证。
- 多显示器、Chromium/Electron（Orca）、异步 resize（Zed）、fullscreen 和非当前 Space 已有真机读取证据；固定尺寸窗口、最小化窗口、应用隐藏组合仍未覆盖。
- 当前机器已授予 Screen Recording，未验证无权限组合。
- 本轮执行的是只读 benchmark，没有跑真实布局 A/B，因此没有把“无新增动画/闪烁”标成已观察事实。
- 空闲唤醒次数暂无稳定、无额外权限的采集方式。

`swift test --package-path .`：300 tests / 51 suites，全绿。

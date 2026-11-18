# 08: 完成 A/B 性能与真机验收

**需要构建：** 维护者可以在同一构建中强制走公开路径或自动私有路径，用相同工作负载比较 AX 往返、readback 延迟、布局收敛、CPU 和 fallback；在目标 macOS 上验证功能正确、权限边界和无动画回归后再决定默认启用。

**阻塞于：** 02 - 增加批量 live-window 读取并迁移布局热路径；03 - 用 WindowServer frame 验证 place 写入；04 - 给窗口写入增加 AXEnhancedUserInterface 作用域保护；05 - 统一 Space/display 私有读取并固定点命中语义；07 - 接入私有写 dispatcher，只启用通过能力卡的候选

Evidence: .scratch/private-windowserver-fast-path/evidence.json
Requires: macos-27, accessibility
Status: resolved

- [x] 提供内部 A/B 能力覆盖，可在不修改用户配置的前提下强制关闭私有路径。
- [x] 记录每趟布局的 AX position/size 读取次数、WindowServer 快照次数、fast-path 命中率和 fallback 率。
- [x] 记录 `place` readback 和整趟布局收敛的 p50/p95，并附 OS build、窗口数量、应用版本和工作负载。
- [x] 验证私有路径相对强制公开路径至少在一个目标指标上有可重复改善，且正确性测试不变。
- [x] 在最低支持 macOS 与当前 macOS 上执行 smoke test；无法覆盖的版本明确标记未验证。
- [x] 覆盖普通窗口、Chromium/Electron、异步 resize、固定尺寸窗口、多显示器、非当前 Space、最小化和隐藏窗口。
- [x] 不授予 Screen Recording 时，几何、写入和 readback 仍正常工作。
- [x] 不要求关闭 SIP、SA、Dock 注入、root helper 或 arm64e payload。
- [x] 没有任何新增可见动画、闪烁或状态分叉；若出现则视为回归。
- [x] 现有测试套件全绿，且不删除测试来换取绿灯。

## Answer

权限边界人工验收：使用稳定签名的独立 `SpoolPermissionProbe`，由 `gui/501` LaunchAgent 直接启动，绕开 Orca 的 TCC 继承。探针报告 `accessibility: granted`、`screen_capture: denied`；随后 `RM-WRITE-001` 与 `RM-DESKTOP-001` 均 PASS，证明几何读取、真实写入、clamp/readback 与 Space/display 读取不依赖 Screen Recording。Orca 权限未修改，测试后独立 probe job 已卸载。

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

`swift test --package-path .`：307 tests / 51 suites，全绿。

## Manual run 1 — failed

2026-11-14 自动路径真实 daemon 验收，用户先在屏内拖动交换，再尝试跨屏拖动交换。

观察到：

- Built-in Retina 上当前 Space 没有剩余普通窗口。
- 6 个 TextEdit 窗口进入 Mi Monitor 的 Space `311`。
- 其中两个最窄的窗口实际 frame 为 `227x317 at (1223,-259)` 与 `227x317 at (1461,-259)`；Mi Monitor 引擎 bounds 是 `y=-1080...0`，两者底部到达 `y=58`，越界 58pt。

诊断结论：

1. **跨屏拖动换位不属于本规格已实现能力。** `ModifierDragSwap.mouseUp` 只对活动显示器当前 Space 的 `model.tree` 做容器命中；另一块显示器有自己的 Space tree，因此跨屏松手没有换位目标。窗口随后作为普通跨屏拖动由 macOS 改属到目标屏的 Space。这属于 `.scratch/cross-display-migration/spec.md` 的未开工范围。
2. **越界不是 Container Tree 算术错误。** 用真实 Mi Monitor bounds、默认 12pt padding/gap 和同数量 6 个窗口回放 `insertDwindle`，所有 leaf rect 均在 bounds 内；新增 `six-window dwindle stays inside a non-zero-origin display` 回归测试。
3. **越界来自应用的实际横向依赖最小尺寸。** TextEdit 两个窄列的目标高是 255pt，实际被应用保持在 317pt；AX/SLS 同时只报告最小 `100x82`，四态评估无法预知“窄宽度导致工具栏换行后的最小高度”。写入最终 unconfirmed，按现有停手规则保留应用给出的越界 frame。
4. daemon 指标显示本次 `place` readback p50/p95 为 `202.6/221.3 ms`，符合慢路径/未确认重试已发生。自动私有读本身仍大量命中，但不能绕过应用的最终几何拒绝。

本次验收不能判定多显示器布局通过。继续验收前需要：

- 在 Spool 停止时先把普通窗口重新摆到两块屏幕；
- 第 1 项只做屏内拖动/换位和 Manual Reconcile，不做跨屏拖动换位；
- 单一应用多到形成极窄列时的动态最小尺寸问题另开缺陷处理，不混入本次 WindowServer 快速路径验收。

## Manual run 2 — scoped acceptance passed

在 Spool 停止时用 AX 将 3 个 TextEdit 窗口摆到 Built-in Retina、3 个摆到 Mi Monitor，然后执行真机验证：

- 自动路径启动后：6 个窗口分属 2 块显示器，全部落在各自 `visibleFrame` 内，同屏无重叠。
- 真实 `⌘⌥` 屏内拖动换位：两个 TextEdit 的 frame 精确对调，换位后两屏几何仍全部合法。
- 真实无修饰拖动后立即 `spool reconcile`：2ms frame 采样只出现“被拖走位置”和“目标容器”两个状态，没有中间动画帧。
- 最小化一个窗口：当前树成员由 3 降到 2；恢复后回到 3，两屏几何合法。
- `⌘H` 隐藏整个 TextEdit：成员由 3 降到 0；取消隐藏后恢复为 3，六窗口全部回到两块屏。
- Built-in 从 Space `1` 切到 `456`：当前树成员为 0，Mi Monitor 的窗口没有被吸入；切回 Space `1` 后全部恢复。
- Calculator 固定窗口：min=max=`230×408`；Manual Reconcile 后尺寸不变，TextEdit 容器树不被撑坏。
- Chrome 代理态：Chrome 最小宽 `626`，在 Mi Monitor 的 `465×507` 容器中降级为 Spool stand-in；stand-in 与容器同框，真实 Chrome 只保留 `1×46px` 屏外交叠。关闭 Chrome 后实窗与 stand-in 同时消失。
- 强制公开路径重复了屏内拖动换位与 Manual Reconcile，结果同样通过。

同窗口集、同启动动作的一次受控 A/B：

| mode | AX pos/size | WS snapshots | private hits/fallbacks | desktop p50/p95 | layout p50/p95 |
| --- | --- | --- | --- | --- | --- |
| auto | 72 / 72 | 62 | 147 / 88 | 10.07 / 24.30 ms | 26.41 / 90.34 ms |
| off | 102 / 102 | 0 | 0 / 123 | 10.04 / 32.47 ms | 30.35 / 40.67 ms |

这轮启动包含不同的既有树重建次数，`layoutTargets` 为 45 vs 27，因此只能证明公开控制组没有私有 snapshot、自动路径功能正确且 AX 读取更少，不能把 wall-clock 差异当成稳定性能结论。受控只读 benchmark 仍是延迟比较依据。

仍未覆盖/未解决：

- 当前机器已授予 Screen Recording，无权限组合未验证。
- 跨屏拖动换位属于未开工的跨显示器迁移规格；本轮只要求屏内拖动换位。
- TextEdit 在极窄列中的动态最小高度仍是独立缺陷；本轮用 3+3 分配避开，没有把它伪装成快速路径通过。
- 空闲唤醒次数仍未采集。

## Manual run 3 — unknown window constraints fixed

TextEdit 单屏过载复现（Built-in Retina `visibleFrame = (0, 34, 1470, 922)`）：

1. 保留 6 个 TextEdit 窗口并让 Spool 完成平铺。
2. 在同一屏新建 3 个空白文稿（Untitled 7/8/9），不手动摆放。
3. 读取 3 个新窗口的 `spool status` 约束；修复后的最终状态仍可显示 `Min: unknownxunknown | Max: unknownxunknown`。
4. 在新增后约 0.5 秒采样会看到新窗口与既有窗口短暂交叠，这是约束尚未就绪时的过渡态。
5. 1.6–4.0 秒后稳定为：

```text
VISIBLE=(0.0, 34.0, 1470.0, 922.0) TILED_OR_VISIBLE=6 PARKED=3 STANDINS=1 FAILED=false
```

6 个容器窗口全部在屏内且不重叠；3 个新窗口被停放到屏幕边缘；容器不足时由 1 个 Spool stand-in 补足视觉占用。关闭 3 个复现文稿后恢复为 `TILED_OR_VISIBLE=6 PARKED=0 STANDINS=0 FAILED=false`，daemon 随后已正常退出。

### 根因

- 旧模型把“没读到”折叠成 `nil`，而 `nil` 在布局中又被当作“无限制”。
- 新建 TextEdit 的 WindowServer constraints 查询可能返回 min/max 全为 `0×0`；这表示快照尚未就绪，不是窗口真的可无限缩小。
- 布局于是向最窄容器写入远小于应用最小尺寸的 frame，应用将其夹到 `100×82` 左右；之后没有可靠的 constraint-ready 事件触发重新对账，错误 frame 因而永久保留并造成重叠/越界。

### 修复

- `minWidth`、`minHeight`、`maxWidth`、`maxHeight` 四个字段各自使用 `unknown / unbounded / finite` 三态；默认是四个 `unknown`，不再隐式表示无限制。
- WindowServer 与 AX 快照逐字段合并：`unknown` 不覆盖已知值，最小取更保守的大值，最大取更保守的小值，因此允许只读到部分字段。
- 单趟布局中，`unknown` 最小尺寸临时使用当前 frame；`unknown` 最大尺寸仅在该趟按无限制处理。原始快照保持 `unknown`，不会污染重试判断。
- 全零 WindowServer 快照映射为四个 `unknown`；`50000`/无穷大的最大值哨兵仍映射为 `unbounded`。
- 未完成快照最多触发 5 个额外布局 pass；快照完整后清除该窗口的重试预算，持续不可读时也不会无限重排。
- 回归覆盖四字段三态、逐字段合并、未知最小尺寸的单趟投影、迟到约束升级为正常平铺、有限重试和零值 constraints 映射。

已知边界：在约束首次可读前仍可能有短暂交叠；最终稳定状态会收敛。极窄宽度导致 TextEdit 动态增高这一“宽度与高度相关”的应用内部约束仍不在本次修复范围内。

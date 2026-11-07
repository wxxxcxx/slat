# Per-window `SLSOrderWindow` order-out 原型（2026-10-26）

**产品决策：NOT ADOPTED（2026-10-26）。** 本原型只保留为拒绝外部窗口
order-out 的证据；Spool 的 parking 与横向离屏存在只使用 visible sliver，
不采用 order-out、minimize/hide fallback 或 SIP 注入。决策见
[ADR 0025](../../adr/0025-visible-sliver-parking.md)。以下原始记录与 evidence
保持不改写。

## 结论

**FAIL / UNPROVEN。** 在当前 macOS 27.0.1 (26A434, arm64) 上，SIP 保持
`enabled`，普通外部 controller 用 `SLSMainConnectionID()` 和
`SLSOrderWindow(cid, foreignWid, 0, 0)` 两次尝试隐藏另一个进程的普通
`NSWindow`，返回码均为 `1000`（`kCGErrorFailure`）。目标窗口仍是同一个
`windowNumber`、同一 frame，继续出现在 `CGWindowList` 的
`onScreenOnly` 结果中，在原位置用全局 HID-tap CGEvent 点击仍会收到
`mouseDown`。

因此没有满足“SLS 成功、CG 不可见、点击不再命中、可恢复”的硬性判断。恢复
调用 mode `1`/relative `0` 和 mode `2`/relative `0` 也均返回 `1000`；由于
窗口本来就没有离开屏幕，本轮不能声称验证了外部窗口的恢复语义。真实标准
应用步骤 (g) 按任务条件标为 **NOT TESTED**。

本轮没有关闭 SIP、没有使用 sudo、没有注入目标 App、没有修改 TCC、辅助功能、
LaunchAgent 或用户配置，也没有碰 Obsidian/Termius/Activity Monitor 等现有
工作窗口。测试只操作本原型自己创建的三窗口 App；实验前已对 direct Spool
service PID 93965 发送 SIGTERM，实验结束时 service 与测试 App 均不在运行。

## 基线与隔离

- 基线：`627cb76ad83e3ef48931719ea25ead423f5ea0a3`
- 当前 worktree：`wxxxcxx/order-out-probe`
- 仅新增本目录与 `docs/README.md` 索引；没有修改产品运行时代码。
- 主工作区中未提交的 `src/manager/windows.rs` 没有被读取为补丁、复制、覆盖
  或提交。

## 构建和运行

先确认 direct service 已停止（不要碰 launchd）：

```sh
ps -p 93965 -o pid=,ppid=,stat=,command=
kill -TERM 93965   # 仅当上面的 PID 确实是 ./target/debug/spool service run
```

然后在**本目录**运行一条命令：

```sh
make run
# 等价于 ./run.sh
```

脚本会严格编译两个无第三方依赖的 Objective-C 程序，启动三窗口测试 App，
等待它发布状态，再运行外部 controller。测试结束后会给测试 App 发 SIGTERM；
若 2 秒内没有退出才对本测试 App 使用 SIGKILL。

预期的当前结果退出码是 `2`（实验完成但结论 FAIL/UNPROVEN，并不是构建错误）。
如需在 shell 中继续执行下一条命令，可使用：

```sh
./run.sh || test $? -eq 2
```

`SERVICE_PID` 默认是 `93965`，只用于生成最终进程状态证据：

```sh
SERVICE_PID=12345 ./run.sh
```

## 权限、SIP 和链接路径

- 不需要关闭或修改 SIP。本机 `csrutil status` 为
  `System Integrity Protection status: enabled.`，私有符号仍可 `dlopen` 并
  到达 WindowServer；但外部窗口写操作被返回 `1000`。
- 不链接私有 framework。程序只用 `dlopen` 加载：
  `/System/Library/PrivateFrameworks/SkyLight.framework/SkyLight`
  再通过 `dlsym` 取符号。
- 公开链接项：`Cocoa`、`ApplicationServices`。
- 点击验证要求当前调用进程具备 CGEvent 发布权限；运行时记录
  `CGPreflightPostEventAccess()`。监听权限和屏幕捕获权限也会记录，但逻辑
  不读取截图。当前运行三者分别记录了 post=`true`、listen=`true`、screen
  capture=`true`，`AXIsProcessTrusted()=1`。这些是现场授权状态，不是本脚本
  申请的权限。
- 如果 post-event 权限为 false，点击证据不能用于判断窗口命中，应视为
  环境不满足，而不是 PASS。
- AppKit/`NSWindow`、CGWindowList、CGEvent 和 controller 的 own-window ABI
  calibration 都在主线程执行。

## 文件

- `order_out_probe_app.m`：创建三个标准 `NSWindow`，标题
  `ORDER-OUT-A/B/C`，固定且互不重叠的 frame。每个窗口的 content view
  把 `mouseDown` 追加到 NDJSON 事件文件；主线程每 100 ms 原子写出每个窗口
  的 `windowNumber/frame/isVisible/isMiniaturized/isKeyWindow/isMainWindow`
  等状态。
- `order_out_probe_controller.m`：通过 `dlopen`/`dlsym` 加载私有符号；读取
  App 状态、CGWindowList、SLS bounds；用全局 HID-tap CGEvent 建立焦点和
  验证点击；执行两次非 key 窗口 order-out/restore 轮次，再做 key-window
  边界测试。它还在自己拥有的一个临时小窗口上校准 mode 语义。
- `run.sh` / `Makefile`：一条命令编译并运行，收集证据，清理测试 App。
- `evidence/`：最后一次运行的原始和结构化证据。

## 声明与实测的 API

`SLSOrderWindow` 没有公开 SDK 头。controller 内声明并在当前系统验证符号存在：

```c
typedef int32_t SLSConnectionID;
typedef int32_t CGError;

SLSConnectionID SLSMainConnectionID(void);
CGError SLSOrderWindow(SLSConnectionID cid, uint32_t wid, int order,
                       uint32_t relativeToWid);
CGError SLSGetWindowBounds(SLSConnectionID cid, uint32_t wid,
                           CGRect *outBounds);
```

当前系统的导出证据在 `evidence/skylight-exports.txt`；本次实际动态解析到的
三个符号都在 `evidence/summary.json` 的 `api` 字段中标记为 present。

### order mode 实测

初始假设是 `0=out, 1=front/above, -1=below`，但 mode `1` 能否恢复隐藏窗口
必须实测。本轮在 controller 自有临时窗口上得到：

| call | relativeTo | result | CG onScreen 观测 |
| --- | ---: | ---: | --- |
| mode 0 | 0 | 0 | false（自有窗口被 order out） |
| mode 1 after mode 0 | 0 | 0 | true（当前系统的自有窗口恢复可见） |
| mode 2 after mode 1 | 0 | 0 | true |
| mode 3 invalid | 0 | 1001 | true，拒绝 |

这只能证明控制器自有窗口上的 mode 行为和参数合法性，不能证明其他进程窗口
有写入权限。对外部测试 App 的窗口，mode 0 返回 `1000`，mode 1/2 也返回
`1000`。因此本轮没有得出外部窗口 mode 恢复能力。

## 逐项结果

最终的 concise 机器可读记录见 `evidence/summary.json`，完整时间线见
`evidence/evidence.json`。

- **(a) 非 focused/key 目标 order-out**：目标 `ORDER-OUT-B` 为同一 App 的
  非 key 窗口，A 为 key/main。两次 `mode=0, relativeTo=0` 均返回 `1000`；
  `CGWindowList onScreenOnly` 仍包含 B，普通列表 `onScreen=true`。A/C 仍
  on-screen，App 进程存活。
- **(b) AppKit 状态**：B 在调用前后都是同一 window object 和同一
  windowNumber（精确 ID 见 `summary.json`），固定 frame 为
  `x=600,y=701,w=480,h=300`，`isVisible=true`、`isMiniaturized=false`、
  `isKeyWindow=false`。它没有离开屏幕，因此 `NSWindow.isVisible` 与外部现实
  在这个失败场景中一致；没有观察到“AppKit 认为 visible 但 WindowServer
  已隐藏”的状态，因为隐藏根本没成功。
- **(c) 原位置点击**：在 B 的 CG bounds 中心用全局 `CGEventPost(kCGHIDEventTap)`
  点击，事件文件新增 B 的 `mouseDown`。这与 FAIL 一致：目标仍可命中。
- **(d) 恢复**：mode 1/relative 0 和 mode 2/relative 0 均返回 `1000`。
  B 的 windowNumber 和 frame 不变、仍 on-screen；但这属于调用未生效，不能算
  成功恢复。A/C 未受影响。
- **(e) key 边界**：先通过真实点击使 A key/main，然后对 A 自身调用 mode 0；
  返回 `1000`，A 仍在屏幕且保持 key/main，没有自动转 key、主窗口异常或
  崩溃。由于 mode 0 未生效，这里没有可观测的“order-out key window”行为。
- **(f) 两轮重复**：两轮均返回 `1000`；失败码稳定，目标都没有被 App
  自动 order-in（因为它从未 order-out）。其他两窗和 App 仍正常。
- **(g) TextEdit/真实标准 App**：**NOT TESTED**。任务要求先让外部 synthetic
  路径成功；本轮不满足该前置条件，因此没有触碰任何用户工作窗口。

## 证据格式和退出码

`run.sh` 每次覆盖 `evidence/` 中这些文件：

- `summary.json`：`spool.order-out-probe.summary.v1`，小而完整的结论、API、
  TCC、mode calibration、两轮 checks 和 key 边界。
- `evidence.json`：`spool.order-out-probe.evidence.v1`，完整 AppKit/CG/SLS
  快照、每次调用、点击尝试和 checks。
- `app-state.json`：测试 App 最后一次周期性全窗状态快照。
- `window-events.jsonl`：每个 `mouseDown` 一行（epoch、title、
  windowNumber、窗口/视图坐标）。
- `sip-status.txt`、`skylight-exports.txt`、`environment.txt`、
  `process-state-after.txt`、`app.log`。

退出码：

| code | 含义 |
| ---: | --- |
| `0` | 所有硬性条件 PASS |
| `1` | 构建/启动/证据写入等基础设施错误 |
| `2` | 实验完成但硬性条件 FAIL 或 UNPROVEN |
| `64` | controller 参数错误 |
| `69` | 检测到 direct Spool service 正在运行，拒绝实验 |

## 证据强度与残余风险

- 该结论只覆盖当前 macOS 27.0.1 26A434 arm64 和普通、未签名、隔离的
  AppKit 测试 App；不能外推到其他系统版本或注入/SA 场景。
- 私有符号存在且自有窗口 mode 0/1/2 可操作，不等于对其他进程窗口有写权限。
  本轮跨进程请求被 `1000` 拒绝。
- CGEvent 点击依赖当前终端/controller 的 TCC 状态；证据中已记录 true。
- 没有使用截图、最小化、Cmd+H、隐藏 App 或注入来伪装成功。
- 真实的长期可行性风险仍是 WindowServer 私有 ABI 的版本变化、窗口 owner
  connection 权限模型，以及 TCC 对合成输入的限制。

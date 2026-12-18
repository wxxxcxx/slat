# Space Lifecycle Commands (`createSpace` / `destroySpace` / `moveSpace`)

> **架构注记（为 owner 明确要求）**：在 SIP-on 环境下，macOS 无公开 Space 创建/销毁/重排 API；owner 在知悉 Mission Control 弹窗闪烁、私有 SPI/AX 节点随 macOS 版本演进可能失效的风险后，仍明确要求落地本特性。经 macOS 27.0.1（arm64, SIP-on）原型实测，三项能力均已打通且**全程不移动鼠标指针**；后续若 macOS 提供更稳定公开接口或更低侵入机制，应优先替换 Mission Control UI 触发路径。

## 1. 背景与目标

为 `spool` 新增三个 macOS Space 生命周期命令及默认快捷键（统一放在无冲突且防误触的 `ctrl+alt` 修饰键族）：

1. **创建 Space**（`createSpace`，CLI `spool action space create`，默认 `ctrl+alt+n`）：在当前焦点显示器新建一个普通桌面 Space。
2. **销毁 Space**（`destroySpace`，CLI `spool action space destroy [current|<space-id>|<index>]`，默认 `ctrl+alt+backspace`）：销毁指定（默认当前）普通桌面 Space。
3. **重排/移动 Space**（`moveSpace`，CLI `spool action space reorder <prev|next|<index>>`，默认 `ctrl+alt+[` / `ctrl+alt+]`）：将当前普通桌面 Space 在当前显示器内左移、右移或移至指定 1-based 索引。

## 2. 经实测验证的底层机制（macOS 27.0.1, SIP-on）

### 2.1 `createSpace`（Mission Control + `WindowManager` AX `AXPress`）
- 通过 `CoreDockSendNotification("com.apple.expose.awake", NULL)`（`ApplicationServices` 动态加载，2 参数约定）打开 Mission Control。
- 在 `WindowManager` 进程的 `AXApplication` 树中定位 `AXIdentifier == "mc.spaces.add"` 的 `AXButton`（实测即使 frame 超出屏幕宽度，`AXPress` 仍直接生效），执行 `AXPress`。
- 轮询 `SLSCopyManagedDisplaySpaces` 读回，确认目标显示器出现新 Space ID。
- 再次发送 `CoreDockSendNotification("com.apple.expose.awake", NULL)` 关闭 Mission Control 并确认无 `ExposeShieldWindow`/`Spaces Bar` 残留。

### 2.2 `destroySpace`（Mission Control + `WindowManager` AX `AXRemoveDesktop`）
- **前置护栏**：
  - 通过 `SLSCopyManagedDisplaySpaces` 解析目标 Space；
  - 若目标不是普通桌面 Space（`SpaceType::UserDesktop`）或为该显示器最后一个普通桌面 Space → 拒绝并返回 `refused`（不打开 Mission Control）。
- 打开 Mission Control，在 `WindowManager` 的 `mc.spaces.list` 子 `AXButton` 列表中按顺序映射到目标 Space，校验其支持 `AXRemoveDesktop`，执行 `AXRemoveDesktop`。
- 轮询 `SLSCopyManagedDisplaySpaces` 读回确认目标 Space 已消失，关闭 Mission Control。

### 2.3 `moveSpace`（SkyLight 私有 SPI `SLSMoveManagedSpaceToDisplayIndex`）
- 通过 `SkyLight.framework` 动态加载 `SLSMoveManagedSpaceToDisplayIndex(cid: i32, space_id: u64, display_identifier: CFStringRef, index: u32)`（**无需打开 Mission Control、无需移动鼠标**）。
- **前置护栏与索引计算**：
  - 当前焦点显示器的当前 Space 必须是普通桌面（`SpaceType::UserDesktop`），全屏 Space 返回 `refused`。
  - 根据 `<prev|next|<1-based index>>` 计算目标 0-based `index`（越界或与当前索引相同返回 `noChange` / `outOfRange`）。
- 调用 `SLSMoveManagedSpaceToDisplayIndex` 后轮询 `SLSCopyManagedDisplaySpaces` 读回确认目标 Space 已出现在目标位置。

## 3. 边界、约束与失败语义

- **读回为准（ADR-0032）**：所有三项操作均以 `SLSCopyManagedDisplaySpaces` 读回结果为权威真相；符号缺失/AX 不可达返回 `unsupported`，超时未观测到变化返回 `failed`（不伪造成功）。
- **不破坏既有 `spool action space move`**：既有 `spool action space move` / `moveContainerToSpace` 继续专指「把窗口/容器移到另一个 Space」；CLI 用 `spool action space reorder` 避免冲突，RPC/配置用 `moveSpace` 与 `moveContainerToSpace` 区分。
- **KnownSpaces 状态**：沿用 ADR-0035，不持久化 per-display Space 顺序，由下一次 reconcile 自然对账。
- **超时与暂停态**：`createSpace` / `destroySpace` / `moveSpace` 涉及系统过渡或异步读回，采用 `LONG_MAIN_THREAD_RPC_TIMEOUT`（30s），沿用现有 `SwitchSpace` / `MoveContainerToSpace` 的暂停态准入策略（Stage Manager 暂停时拒绝）。

## 4. 三层接口契约

| 层级 | 创建 Space | 销毁 Space | 重排/移动 Space |
|---|---|---|---|
| CLI | `spool action space create` | `spool action space destroy [current\|<space-id>\|<index>]` | `spool action space reorder <prev\|next\|<index>>` |
| 配置 `action` | `createSpace` | `destroySpace` | `moveSpace`（带 `direction: prev\|next` 或 `index: 1..N`） |
| RPC `method` | `createSpace` | `destroySpace` | `moveSpace` |
| 默认快捷键 | `ctrl+alt+n` | `ctrl+alt+backspace` | `ctrl+alt+[` (`prev`) / `ctrl+alt+]` (`next`) |

- RPC 成功响应体：
  - `createSpace`：`{"outcome": "created"|"unsupported"|"failed", "spaceId": <u64>?}`
  - `destroySpace`：`{"outcome": "destroyed"|"refused"|"notFound"|"unsupported"|"failed", "spaceId": <u64>?}`
  - `moveSpace`：`{"outcome": "moved"|"noChange"|"refused"|"outOfRange"|"unsupported"|"failed", "spaceId": <u64>?, "index": <usize>?}`
- Swift IPC DTO 通过 `typeshare` 同步生成并通过 `./scripts/check-ipc-schema`。

## 5. 验证策略

- **确定性测试**：覆盖全部 outcome、护栏（最后一个普通 Space / 全屏 Space 拒绝销毁、全屏 Space 拒绝重排、越界索引、同位置 `noChange`）、读回成功/超时失败、Mission Control 必关保障、配置解析与 4 条默认绑定（`ctrl+alt+n`/`backspace`/`[`/`]`）、CLI 解析与 Swift IPC 一致性。
- **真机回归登记**：在 `docs/agents/real-machine-regression.md` 与 `scripts/real-machine-regression` 双向登记 `RM-SPACE-LIFECYCLE-001`（标记 `待人工验收`）。

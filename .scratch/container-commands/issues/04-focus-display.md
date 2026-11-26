# 04: 切换 Focus Display

**需要构建：** 用户可以用方向或 DisplayID 把键盘焦点交给另一块显示器；空显示器只移动指针，后续相对 Space 命令继续使用该 Focus Display。

Blocked by: 01 强类型热键命令与共享 action 描述

Evidence: .scratch/container-commands/evidence.json
Requires: multi_display

Status: resolved

- [x] `focusDisplay` 支持方向与精确 DisplayID。
- [x] 优先激活目标显示器当前 Space 最新的 managed window；split 激活 active leaf。
- [x] 没有可激活窗口时移动指针，不伪造系统焦点。
- [x] Focus Display 状态可被后续相对 `switchSpace` 使用。
- [x] 单显示器方向目标返回 `noNeighbour`。

## Answer

- `focusDisplay` 的方向与精确 `DisplayID` 使用同一 typed target。精确 ID 不存在
  返回 `failed`，同显示器返回 `noop`，单显示器方向目标返回 `noNeighbour`，
  且失败/no-op 路径不改变 Engine、Focus Display、pointer 或 layout 状态。
- 目标显示器当前 Space 的 managed window 按 CG front-to-back 顺序选择，仅接受
  `WindowLayer::Normal`；Dock/panel/Desktop 等非 Normal layer 被跳过。若目标 Space
  的 remembered focus 是包含 frontmost window 的 split，则保留 split 并激活其
  active descendant。
- 没有可激活窗口时只移动指针，不伪造窗口焦点。被空目标显示器抑制的旧系统
  焦点绑定旧窗口与指针位置；同一旧焦点不会把 Focus Display 拉回，系统焦点或
  指针变化后会解除抑制并重新采纳实际焦点。
- Focus Display 状态会随精确跨屏 `switchSpace`、`focusDisplay` 和真实焦点变化
  更新，后续相对 `switchSpace` 继续作用于该显示器；空 Space 目标也保留该状态。
- CLI、RPC、Lua typed target、默认键位和 hotkey router 均覆盖 direction 与
  `displayId`。E2E 覆盖成功 exact ID、缺失 ID 的非零退出和 RPC 参数。

完整验证均为 PASS：

```sh
swift test --package-path .
cargo test --workspace
./scripts/check
./scripts/test-fast
./scripts/test-contract
./scripts/test-e2e
./scripts/test-system
./scripts/build
```

`feature-preflight --json` 的 `multi_display` 为 PASS。多轮双轴 review 发现的
frontmost 选择、非 Normal layer、跨 reconcile Focus Display、exact-ID 失败语义、
读取失败和失败原子性问题均已修复。

真机闭环：新增 core case `RM-FOCUS-002 — Focus Display cross-display command`。
它在两块显示器之间验证 `focusDisplay` 方向与精确 DisplayID 路径，确认实际
AX focused window 属于目标显示器当前 Space，且 daemon `focusedWindowID` 与
系统焦点一致。`./scripts/real-machine-regression run --case RM-FOCUS-002 --json`
在 run `20261118T010151-82999` 为 PASS。

空显示器 pointer-only 与 Focus Display 后续相对 Space 状态仍由 deterministic
daemon tests 覆盖；RM-FOCUS-002 不伪造该环境结论。

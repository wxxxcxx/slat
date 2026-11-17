# 03: 切换 Focus Display 的 Space

**需要构建：** 用户可以切换 Focus Display 的当前 Space，并在切换后聚焦目标 Space 记住的 Focused Container。

Blocked by: 01 强类型热键命令与共享 action 描述

Requires: active_multi_space

Status: ready-for-human

- [ ] `switchSpace` 支持 `next`、`prev` 与精确 SpaceID。
- [x] 相对切换只遍历 ordinary desktop Space 并循环。
- [x] 单 ordinary Space 返回 `noop`。
- [x] 切换后恢复 remembered Focused Container；split 会激活 active descendant window。
- [ ] CLI、Lua hotkey 与真实 Space current/active 读回形成闭环。

## Answer

- `SpaceSwitchOutcome` 保持为平台 adapter 结果；daemon command 使用独立的
  `SpaceSwitchCommandOutcome`，因此可在平台已经切换、但 remembered focus
  激活失败时返回 `switchedFocusFailed`。平台 `Switched` 与 `Noop` 都会提交
  本地 engine/adopt/layout/focus 状态；平台 `Unsupported`/`Failed` 不改状态。
- `switchSpace` 的 remembered Tiling split 会激活 active descendant，
  remembered Floating Container 会激活对应浮窗。空目标 Space 不伪造窗口
  焦点，但会保存目标 Focus Display，后续 `next`/`prev` 继续作用于该显示器。
- 相对目标只遍历 `SpaceType::UserDesktop` Space 并循环；单 ordinary Space
  返回 `noop`。精确 `spaceId` 解析与 CLI、Lua action、hotkey router 使用同一
  typed target。
- 多轮双轴 review 发现的 outcome 混淆、stale `noop`、空副屏后 Focus Display
  丢失以及激活失败假成功问题均已修复。

定向验证：

```sh
cargo test -p spool-daemon switch_space
cargo test -p spool-domain display::tests
cargo test --workspace
swift test --package-path .
```

完整确定性门禁：`./scripts/check`、`./scripts/test-fast`、
`./scripts/test-contract`、`./scripts/test-e2e`、`./scripts/build`。

真机边界：`./scripts/real-machine-regression run --case RM-SPACE-001 --json`
在 run `20261117T220608-23014` 仍为 `BLOCKED`。preflight 能看到两块显示器，
但 helper 成为前台后 Focus Display 是有 1 个 ordinary Space 的内置屏；该
profile 不满足本票真实 current/active 读回。未勾选真实闭环验收，也未把
BLOCKED 写成 PASS；需人类在有多个 ordinary Space 的 Focus Display 上重跑。

`./scripts/test-system` 也按要求运行，但当前双屏环境仍在既有
`multi_display_restore` fixture 报 `second-display frame was unreadable`；
cleanup 每次通过。该失败与本票的 Space focus 逻辑无可归因证据，未写成 PASS。

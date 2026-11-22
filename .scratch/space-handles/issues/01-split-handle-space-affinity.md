# 01: Split Handle 绑定 Visible Space 并中止跨 Space 拖动

Status: resolved
Blocked by: none
Requires: none
Evidence: .scratch/space-handles/evidence.json

**需要构建：** 用户在 Space A 调整比例、切到 Space B 再切回 A 时，只看到 A 自己的把手与比例；A 不可见时其把手立即收起并保留复用。拖动 A 的把手期间若 A 离开 Visible Space，本次手势中止，后续指针事件不会再调整 A 或 B。Focus Owner 变化本身不改变可见 Space 的把手集合，仓库也不新增 maximize 状态。

- [x] Split Handle 拖动捕获所属 Space；motion 与 mouse-up 在 Space 不再是当前 Space 或边界失效时取消，不修改其他 Space。
- [x] 可见性同步即使不执行布局，也会按每个 Visible Space 的当前 Window Chain 与 Slot Profile 刷新 placements；无平铺边界的 Space 收到空集合。
- [x] 显式切 Space/Focus Display 后立即收敛旧 Space 的把手；切回时复用该 Space 的窗口与原始比例。
- [x] Space/Display 事件后的同步只取消所属 Space 已不可见的交互，不因另一块屏的无关事件全局取消。
- [x] Focus Owner 在同一或另一 Visible Space 内变化时不单独隐藏 Split Handle。
- [x] Split Handle 保持 nonactivating panel、transient 单 Space affinity、忽略窗口循环且不加入所有 Space；不进入 Window Chain、Floating Layer、Focus Owner 或 managed Window Class。
- [x] 测试覆盖 A→B→A、拖动中 Space 不可见、无布局同步、空 Space、Focus 变化和 presenter 最终调用。
- [x] `cargo test --workspace`、`swift test --package-path .`、`./scripts/check`、`./scripts/test-fast`、`./scripts/test-contract`、`./scripts/test-e2e`、`./scripts/build` 通过；`./scripts/test-system` 已执行并记录 environment-blocked，不冒充 PASS。
- [x] 本票不声称真实双屏或人眼视觉结论；相关真机验收由后续 `multi-display` / `visual-observation` ticket 承担。

## Answer

已实现。`SplitHandleDrag` 在开始时记录 SpaceID，motion 与 mouse-up 必须同时匹配当前 Space 和仍存在的 Split 边界；失配时结束手势、复位 cursor、释放 Gate，不再向任何 Space 应用 ratio。Visible Space 同步现在无论是否执行布局都会按各 Space 的 Window Chain + Slot Profile 发布 placements，并显式向无边界 Space 发送空集合；显式 Space/Focus Display 切换会立即刷新可见集合，切回后保留原 Slot Profile。Space/Display 事件只读取当前可见事实并取消所属 Space 消失的交互，另一块屏上的无关拖动不受影响。Focus Owner 不单独控制 Split Handle 可见性。

平台窗口继续保持 nonactivating、transient、`ignoresCycle`、非 `canJoinAllSpaces`；系统 probe 新增对 nonactivating、first-mouse、collection affinity 的断言。新增 host 测试覆盖 A→B→A、无布局同步、空 Space、拖动中 Space 消失、另一屏无关切换与 Focus 变化。

### Verification

- `cargo test --workspace`：PASS；全部 workspace suites 通过。
- `swift test --package-path .`：PASS，15 tests / 3 suites。
- `./scripts/check`：PASS，workspace checks 与 document contracts 通过。
- `./scripts/test-fast`：PASS。
- `./scripts/test-contract`：PASS。
- `./scripts/test-e2e`：PASS。
- `./scripts/build`：PASS，staged `.build/product/`。
- `./scripts/test-system`：`BLOCKED (environment)`，未记为 PASS。权限本身已授予，但系统 probe 在本票代码路径之前失败于 `AX↔CGWindowID lookup: AX attribute AXWindows timed out`，并伴随大量 `AXObserverAddNotification(... AXError(-25204/-25207/-25211))`。两次运行均在同一位置失败，cleanup 显示无残留 daemon/helper/temp bundle。

### Evidence

- 结构化证据：`.scratch/space-handles/evidence.json`；`outcome: PASS` 仅覆盖 `Requires: none` 的确定性/契约范围，并在 `environment_blocked` 中单独记录 `./scripts/test-system`。
- Environment-blocked 日志：`/tmp/spool-space-handles-test-system-rerun.log`（同一失败另见 `/tmp/spool-space-handles-test-system.log`）。
- 摘录：`accessibility_permission=granted screen_capture_permission=granted`；`system_probe=failed reason=AX↔CGWindowID lookup: AX attribute AXWindows timed out`；`system probe cleanup: no orphaned daemons, helpers, or temporary bundles`。
- 真机 Space 切换、非激活焦点行为、双屏与人眼视觉验收不在本票声称 PASS；由 `03 — 真机验证 Space 切换、拖动中止与把手非激活` 保持 `ready-for-human` 待人工验收。
- 代码审阅未发现高/中严重度遗留问题。

## Comments

- 2026-11-22：运行时实现提交为 `f1ac7a41`；本提交为 docs-only closeout。

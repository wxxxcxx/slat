# 01: Split Handle 绑定 Visible Space 并中止跨 Space 拖动

Status: claimed
Blocked by: none
Requires: none
Evidence: none

**需要构建：** 用户在 Space A 调整比例、切到 Space B 再切回 A 时，只看到 A 自己的把手与比例；A 不可见时其把手立即收起并保留复用。拖动 A 的把手期间若 A 离开 Visible Space，本次手势中止，后续指针事件不会再调整 A 或 B。Focus Owner 变化本身不改变可见 Space 的把手集合，仓库也不新增 maximize 状态。

- [ ] Split Handle 拖动捕获所属 Space；motion 与 mouse-up 在 Space 不再是当前 Space 或边界失效时取消，不修改其他 Space。
- [ ] 可见性同步即使不执行布局，也会按每个 Visible Space 的当前 Window Chain 与 Slot Profile 刷新 placements；无平铺边界的 Space 收到空集合。
- [ ] 显式切 Space/Focus Display 后立即收敛旧 Space 的把手；切回时复用该 Space 的窗口与原始比例。
- [ ] Space/Display 事件后的同步只取消所属 Space 已不可见的交互，不因另一块屏的无关事件全局取消。
- [ ] Focus Owner 在同一或另一 Visible Space 内变化时不单独隐藏 Split Handle。
- [ ] Split Handle 保持 nonactivating panel、transient 单 Space affinity、忽略窗口循环且不加入所有 Space；不进入 Window Chain、Floating Layer、Focus Owner 或 managed Window Class。
- [ ] 测试覆盖 A→B→A、拖动中 Space 不可见、无布局同步、空 Space、Focus 变化和 presenter 最终调用。
- [ ] `cargo test --workspace`、`swift test --package-path .`、`./scripts/check`、`./scripts/test-fast`、`./scripts/test-contract`、`./scripts/test-e2e`、`./scripts/build` 通过；`./scripts/test-system` 已执行并记录 environment-blocked，不冒充 PASS。
- [ ] 本票不声称真实双屏或人眼视觉结论；相关真机验收由后续 `multi-display` / `visual-observation` ticket 承担。

## Answer

（实现后填写。）

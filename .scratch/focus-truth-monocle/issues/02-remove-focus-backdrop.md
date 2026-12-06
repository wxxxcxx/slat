# 02: 删除 Focus Backdrop 全链路（Underlay 其余状态保留）

**需要构建：** 用户不再看到常驻的焦点背板——平铺焦点窗口外那圈亮色磨砂带与细边框消失；拖动源/拖动目标/目标激活的底色与轮廓、调整比例的容器高亮、最大化边框全部照旧。引擎里 focus 不再参与 Backdrop 计算：底板的候选集、优先级表、呈现规格、Underlay 图层与 `present_backdrop` 都不再读焦点。

**阻塞于：** 00「ADR 与 GLOSSARY 校准」、01「未知配置键全仓降级为警告，并新增 focusRing 配置段」

**状态：** ready-for-human（真机项待人工验收）

**依据：** `.scratch/focus-truth-monocle/spec.md` §实现决策 B

- [x] `BackdropState` 不再有焦点变体；优先级表为 `dragTargetActive > dragTarget > dragSource > splitResize > maximized`，两个颜色都关掉时下沉的规则不变
- [x] 底板候选集、底板面计算、呈现规格、Underlay 面板与 `present_backdrop` 全部不再接收或读取焦点；焦点不再影响任何底板图层
- [x] 拖动源/拖动目标/目标激活的底色与 Overlay 轮廓、调整比例高亮、最大化边框的现有行为逐项不变
- [x] 删除 `backdrop` 段对 `focus` 的校验条目与 `BackdropConfig` / 呈现规格里的焦点字段；旧配置里残留的 `backdrop.focus` 走票 01 的「未知键 → 警告」路径，只警告不失效
- [x] 测试：底板面计算在只有焦点时返回空；优先级表逐支；Underlay 图层事实在无手势、无最大化时为零；既有任务制测试全部更新到新状态集
- [x] `cargo test -p spool-domain -p spool-platform -p spool-daemon` 全绿，`./scripts/check` 绿；未修改 `docs/`、`GLOSSARY.md`（票 00 负责）、`crates/spool-cli`、`crates/spool-config`、`.scratch/focus-truth-monocle/spec.md`

## 实现记录（2026-12-06，票内提交）

- `BackdropState` 剩 5 态：`DragSource / DragTarget / DragTargetActive / SplitResize / Maximized`；`ALL` 为 5。窗口优先表 `WINDOW_STATE_PRIORITY` 收为 3 项（三个拖拽态），`SplitResize`/`Maximized` 作为单例模式在表前解析，整体顺序不变。
- `BackdropCandidates.focus` 字段删除；`present_backdrop` 不再读 `focus_owner.tiling_window_id()`（`focus_owner` 仍用于 Slot Drag Handle，未动调用时机）。
- `BackdropConfig.focus`、`validate/layout.rs` 的 `focus` 校验条目、`BackdropPresentationSpec.focus` 删除；`default.toml` 的 `backdrop` 行与注释去掉 `focus`。
- Underlay：删除 `UnderlayPanel::focus_layer`、`SystemUnderlay::{corner_radius, border_width, focus_rect}`（全部只服务焦点 band）；面板层级改读新常量 `BACKDROP_BAND_WINDOW_LEVEL`（`presentation/backdrop.rs`）。
- 系统探针（`crates/spool-platform/src/bin/spool_system_probe/`，brief 未列、为让树编译必须改）：`focus_floating/focus.rs` 的 `present_and_verify_bubble` 改为 `present_and_verify_no_band`，RM-FOCUS-001 现断言焦点变化后 Underlay 为 0 层；`interaction/underlay_contract.rs` 的样本 band 从 `Focus` 改 `Maximized`。
- 旧 `backdrop.focus` 走票 01 的未知键警告：`unknown_keys.rs::a_legacy_backdrop_focus_key_only_warns_and_keeps_its_siblings` 断言路径恰为 `backdrop.focus`、兄弟键保留；`crates/spool/tests/config_cli/commands.rs` 同步期望路径。
- 账本：`.scratch/rust-core-rewrite/test-ledger.toml` 的 `containertreetests-1.replacement` 追加 10 条改名记录与 6 条删除记录（`scripts/check-ledger` 门禁要求）。
- 双轴评审修复：删除 `present_backdrop` 里只为焦点 band 服务的 `visible_backdrop_surfaces` 覆盖过滤（焦点消失后为死代码）及 6 个随之恒真的 coverage 测试；清理 10 处仍提「focus backdrop / focus band」的生产注释与 1 处错误串；RM-FOCUS-001 探针注释改为如实描述「钉住 presenter 半边」。
- 门禁：`cargo test -p spool-domain -p spool-platform -p spool-daemon -p spool-config -p spool` 全绿；`./scripts/check` exit 0；`cargo fmt --all -- --check` 通过。
- **范围外待办（本票未改，需编排者分派）**：`docs/agents/real-machine-regression.md:318-326`（RM-FOCUS-001 的 Method/Pass 仍写「呈现 focus bubble」）与 `scripts/real-machine-regression:274-278`（case 描述/步骤/Pass 同样仍写 focus bubble）与新探针断言矛盾；`README.md:304,312` 仍描述焦点底板。按旧 Pass 条款记录 RM-FOCUS-001 为 PASS 将是失实证据。
- 真机（`待人工验收`，未勾选、未运行）：RM-FOCUS-001 探针改为「焦点变化后 Underlay 零层」；需人工确认平铺焦点窗外不再有亮色带与细边框，且拖动源/目标/目标激活轮廓、调整比例高亮、最大化边框照旧。

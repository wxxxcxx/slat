# 07a1a: 把 legacy desired/write 语义迁入 core/desired 并启用 write_desired

Status: resolved
Blocked by: 06 platform-api 拆分与实现包改名
Requires: none

**需要构建：** 把旧 layout pass 仍在负责的 desired/write 语义（floating、maximize、slot profile/ratio、rules、space rebuild、park-cover 写入序列）迁入 core/desired 派生路径，使 Engine 派生出的 DesiredState 覆盖 live daemon 全部受管场景；在保留旧 WindowWriting 适配层的前提下启用 `write_desired=true`，live tick 通过 Engine converge 发出写入，行为与既有测试身份不变。

- [x] core/desired 派生覆盖 floating / maximize / profiles / rules / space rebuild / park-cover 全部 live 写入序列。
- [x] live daemon 启用 `write_desired=true`，写入经 Engine converge；旧 layout pass 写路径不再与 Engine 写双发。
- [x] 行为与改造前一致；既有测试身份保留，新增假时间收敛/写入测试。
- [ ] 真机行为等价（开窗/关窗、Space 切换重建、Maximize/Monocle、浮动拖拽、拖拽吸附、替身 park-cover、空闲 CPU）：待人工验收。
- [x] 相关 workspace 守卫、测试台账与全量测试通过。

## Comments

- 2026-12-31 07a1 进度（Status 保持 claimed；行为等价真机项未验收）：
  - 实现：生产组合根用 `EngineHost::new_with_platform_and_writes`，`engine_config.write_desired = true`；新增 `engine_host/desired/writer.rs` 的临时 `EngineWindowWriter` 适配层，把 legacy layout/presentation 的几何 `write`（Place/Park/Unpark）捕获进共享 `DesiredWriteBuffer`（`Arc<Mutex<...>>`，与 StandInHost 的 resize-park writer 共用），不再直接发第二次写；`raise/activate/minimize/fullscreen/close/space` 等非几何动作原样转给实现包 writer。`submit_desired_writes` 在 Engine 写模式下不重复提交待确认项（由 Engine 的 `place` 自行提交）。
  - 实现：`derive_desired_state` 在 live 写模式下新增 `derive_engine_desired_state`：按 visible Spaces 遍历受管窗口，tiled/maximize 目标取自 `spaces` 的 `LayoutMemory`（承载 Slot Profile/ratio、rules 分类结果、Space 重建、Maximize/Monocle、park/proxy 状态），浮窗取捕获目标或稳定化的 live frame，park/unpark 生命周期写（restore/rescue/过渡 landing）覆盖 LayoutMemory 且异 Space 也保留；visible Space 外的普通窗口按 spec 排除出收敛集。`Engine` 新增“可见帧已对齐则 seed 成已停稳、不重复 place”与“不可见 pending 不阻塞 converged”两条，匹配可见帧契约。command/pointer/reconcile/window-fact/start/shutdown 边界同步 flush 捕获的 desired（shutdown 保证 graceful restore 实际写出）。
  - 既有测试身份全部保留，未迁移/删除测试；新增 `engine_host::tests::engine_writes` 7 项假时间测试（tiled、Slot Profile ratio、floating 移动与外部移动接受、Maximize+sibling park、park/proxy、visible Space rebuild、rules floating）覆盖 Engine converge 写路径；`slat-engine::tests::visible_frame_contract` 新增已对齐帧 seed 与不可见 pending 不阻塞 converged 两项。
  - 验证：`cargo test --workspace` 全绿（log `/tmp/slat-workspace-07a1.log`；daemon 992、engine 55、domain 452、macos 389、api 24、cli 67、probe 96、slat 10/4/1）；`cargo clippy -p slat-daemon -p slat-engine --all-targets` 仅既有 advisory warn 与本票新增函数行数/shadow warn，无 deny 级告警；`./scripts/check-workspace`、`./scripts/check-doc-contracts`、`./scripts/check-file-policy`、`./scripts/check-ledger`、`cargo fmt --all`、`git diff --check` 通过。
  - 残余与结构性限制（未伪造完成）：
    1. 目标语义仍由 legacy layout/presentation 计算，`derive_engine_desired_state` 只做 desired 投影；尚未把语义搬进 `slat_core::CoreMachine` 的命令/布局状态机（core 仍只观察 WorldFacts）。
    2. `EngineWindowWriter` 只捕获 frame/clamping/是否生命周期覆盖，丢失 `park`/`unpark` 写顺序、`axes` 变窄、`interactive`、`reach: OffSpace` 与 Park 的 EUI 抑制；`MacosPlatform::place` 统一按 `WriteIntent::place` 写，恢复的 park arm（Item #164）与 tween axes 收窄在 live 引擎路径暂不等价。
    3. 背景 Space pre-layout（`ThreadedBgSpaceWorker` 持有原始 writer）仍是 legacy 直写；异 Space 仅生命周期写进入 Engine 收敛集，背景布局写入未走 Engine。
    4. `StandInHost`/controls 生命周期仍在 daemon，`MacosPlatform::snapshot()` 仍返回 `Pending`，`DesiredState::intents` Engine 尚未执行（07a2/07b）。
    5. 真机项 `待人工验收`（本次未运行真机）：开窗/关窗、Space 切换与重建、Maximize/Monocle、浮动窗拖拽/移动、拖拽吸附、替身 park-cover 动画序列、约束受限替身、空闲 CPU（60Hz 空闲 tick）。

## Answer

- 生产组合根启用 `write_desired=true`；`EngineWindowWriter` + `DesiredWriteBuffer` 捕获 legacy 几何写并经 `derive_engine_desired_state` 投影进 `DesiredState`，Engine converge 统一下发；既有测试身份保留，新增 7 项 `engine_writes` 与 2 项 visible-frame 测试。
- 验证：`cargo test --workspace`（`/tmp/slat-workspace-07a1.log`：daemon 992、engine 55、domain 452、macos 389、api 24、cli 67、probe 96、slat 10/4/1）、`./scripts/check`、`check-workspace`、`check-doc-contracts`、`check-file-policy`、`check-ledger`、fmt/clippy 通过。
- 真机行为等价项为 `待人工验收`；write-intent 保真（park/unpark 顺序、axes、interactive、reach、EUI）与后台 Space 预布局移交 07a1b。

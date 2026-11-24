# 05 — 文档、默认值与迁移收尾

Status: ready-for-human
Blocked by: 02, 03, 04
Requires: macos-27, visual-observation

Type: task

**解除条件**：02–04 已落地，owner 的答案已写回 ADR-0029（2026-11-24）。

## 目标

用户能在 README 里查到完整的 `backdrop` 配置、默认值与迁移结论；GLOSSARY 用一套术语描述
五个状态；内置默认配置与真机回归登记同步；升级说明明确「不需要改配置」。

## 背景

- README「配置」段（`README.md:95-190`）目前只讲 `spacePadding` / `containerPadding` /
  快捷键，颜色与底板没有任何用户文档。
- `GLOSSARY.md:189-190` 仍把 Focus Backdrop 描述成唯一形态。
- 内置默认 `crates/spool-config/resources/default.lua` 会在 01–04 逐步长出 `backdrop` 段，
  本票负责把它整理成用户可读的注释版本。
- 真机文档 `docs/agents/real-machine-regression.md` 的允许改动被证据契约限制在
  `## Current HEAD Evidence`（`docs/agents/issue-tracker.md:44-53`），因此新 case 只能随
  **产生新证据的 runtime commit** 登记，不能出现在纯文档提交里。

## 修复

1. **README**
   - 在 Lua 示例中加入完整 `backdrop` 表（六个状态 + `enabled`），逐行注释；
   - 新增一小节：颜色语法（`"none"` / `#RRGGBB` / `#RRGGBBAA` / 语义名）、
     状态与优先级一句话说明、默认值表格、「浅色桌面建议改深色边框」；
   - 迁移段补一句：**不需要改任何配置**；默认行为与升级前一致，
     唯一可见变化是拖动反馈的轮廓从窗口可用区外移到容器矩形（若 owner 接受合并）；
   - 指向 `docs/adr/0029-backdrop-is-a-state-indicator.md` 与
     `.scratch/backdrop-states/spec.md`。
2. **GLOSSARY**
   - 新增 **Backdrop（状态底板）**、**Backdrop State（底板状态）**、
     **Backdrop Surface（底板面）** 三个词条；
   - 改写 **Focus Backdrop**：它是 `focus` 状态，不再是唯一形态；
   - 在 **Split Handle** 词条补一句：拖动时会点亮 `splitResize` 底板面。
3. **内置默认**：整理 `default.lua` 的 `backdrop` 段注释（值保持内置默认，不写死用户偏好）。
4. **CLI 可见性**：确认 `spool config show` / `config check` 能展示并校验新字段；
   如需新的错误信息，保持现有「带行号 + 整份回退」策略。
5. **真机登记**：新增 `RM-VISUAL-005 — Backdrop states (focus / drag / resize / maximized)`，
   与产生新证据的 runtime commit 同批提交；case 的 Pass 条件覆盖五态轮换、
   默认配置逐像素不变、逐状态关闭、整体关闭、Space 切换无残留。
6. **覆盖账本**：若 02 删除了旧测试用例，按 `test-ledger.toml` 的要求在同一提交更新记录并写明
   可执行替代证据。

## 测试范围

```shell
cargo test -p spool-config
cargo test -p spool
swift test --package-path .
./scripts/check-doc-contracts        # 若本机可用；纯文档提交不得改 frozen 区段
```

覆盖：

- README 中的示例能被 `spool config check` 通过（把它抄进一个临时文件求值）。
- `default.lua` 的 `backdrop` 段解析出的配置等于 `BackdropConfig::default()`。
- GLOSSARY 不再出现「backdropSpread」以外的过时说法（配置已删，仅历史词条保留）。

## 真机验收

1. README 的默认示例粘贴进 `~/.config/spool/init.lua` 后，观感与不配置时一致。 `待人工验收`
2. README 的颜色示例改一个状态后，重启 daemon 只有该状态变色。 `待人工验收`
3. `RM-VISUAL-005` 由人类完成 prepare/verify 并附证据；缺少 `visual-observation` 时保持 `BLOCKED`，
   不得写成 PASS。 `待人工验收`

## 边界

- 不改 runtime 行为；本票只收口文档、默认文件与登记。
- 不在纯文档提交里改 `docs/agents/real-machine-regression.md` 的 case 区段。
- 不把真机项标成通过。

## Answer

文档与默认值已收口（w-implement）。

- README「状态底板」一节：六个状态的默认 `background` / `border` 表格、颜色语法、
  12% 语义 alpha、优先级、最大化几何例外、`border` 归属（拖动三态保留给后续
  Floating overlay 阶段，backdrop 不画）、以及如实的升级影响（旧 Slot Drag 轮廓已退役，
  overlay 接管前拖动三态暂时没有轮廓）。Lua 示例已与 `default.lua` 逐项一致
  （含 `splitResize.background = "accent"`）。
- `GLOSSARY.md`：新增 Backdrop / Backdrop State / Backdrop Surface，改写 Focus Backdrop、
  Split Handle、Presentation Spec、Resident Handle Window 与 Slot Drag 词条。
- `default.lua`：`backdrop` 段补齐六态与注释；与 `BackdropConfig::default()` 逐项相等。
- `cargo test -p spool --test config_cli` 覆盖 `config show/check` 对 bundled default 的使用。
- 测试账本：01 票已为删除的焦点放置测试记录替代 evidence；02–04 只改断言、未删除测试。

评审（w-code-review，规范轴 + 规格轴）发现并已修复：README 把 `splitResize` 的默认
background 写成 `"none"`（与代码/`default.lua` 矛盾，用户照抄会丢底色）；拖动轮廓归属
用现在时，与「overlay 尚未接管」自相矛盾；迁移句暗示轮廓仍在别处绘制，实际旧轮廓已随
`SlotDragFeedback` 退役、overlay 前完全没有；默认值表格缺 `background` 列与拖动三态的
默认 border。均已按代码与 ADR-0029 修正。spec §4 的示例默认值同步修正。

**未完成（留给真机）：** `RM-VISUAL-005` 按证据契约只能在**产生新证据的 runtime commit**
里登记进 `docs/agents/real-machine-regression.md`；本次未运行真机 probe，也未改该文件。
下列真机观察项保持 `待人工验收`，因此本票不置 `resolved`。

真机观察步骤（给 owner）：

1. 默认配置启动 daemon，用一个平铺窗口确认焦点底板仍是白 1pt、无额外底色。
2. `backdrop.focus.border = "#FF3B30"` 重启，确认只有焦点边框变红、位置不变。
3. 按住 Slot Drag Handle 拖动：确认源/目标**没有** Spool 轮廓（overlay 阶段前预期如此）；
   给 `dragTarget.background = "accent"` 后重启，确认候选目标的 padding 带出现半透明底色，
   悬停目标切换时底色跟着换、不闪新窗口。
4. 按住 Split Handle 拖动：确认被调整的整块区域出现 accent 半透明底 + accent 边框，
   松手立即消失，比例结果不变。
5. `⌥Enter` 放大：确认屏幕可用区边缘出现 accent 边框、菜单栏/Dock 不被遮住；再次
   `⌥Enter` 或关闭窗口后边框消失并回到焦点底板。
6. 切换 Space 再切回，确认底板立即出现、无残留；`backdrop.enabled = false` 重启后
   所有底板消失。

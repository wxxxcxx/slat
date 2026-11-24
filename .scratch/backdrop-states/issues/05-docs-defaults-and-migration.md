# 05 — 文档、默认值与迁移收尾

Status: ready-for-agent
Blocked by: 02, 03, 04
Requires: macos-27, visual-observation

Type: task

**解除条件**：02–04 落地，且 owner 对 spec 开放问题的答案已写回 ADR-0029。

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

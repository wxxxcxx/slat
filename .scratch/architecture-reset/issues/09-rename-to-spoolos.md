# 09 — 改名为系统能力层

Status: resolved
Blocked by: 08

## 目标

基础库改名为系统能力层。这是纯机械替换，但影响面最大，所以排在最后。

## 背景

基础库今天的名字暗示"Spool 的工具箱"，也就是什么基础东西都能往里放——这正是配置 1406 行与"键位映射表跨模块"那类错位的心理根源。改成明确说"这是系统能力层"的名字之后，"这个文件该不该放这里"就有了可回答的判据。

## 范围

- 模块名与目标名替换为 `SpoolOS`。
- 测试目标与测试目录跟着改名。
- 文档里的模块路径、目录树、术语表条目同步。
- 示例程序跟着改。

## 事实

- 名字在源码与文档里出现 167 次，分布在 77 个文件（源码 48、测试 24、示例 2，加构建清单与若干文档）。
- 机械替换能覆盖绝大部分。真正的风险点只有两处：构建清单里目标名与产品名必须同时改；测试目录改名后，十四份测引擎的测试文件仍住在这个以能力层命名的目标里。

## 测试

不新增测试。全部既有测试必须通过，且数量不变。

## 验收

- 旧名字在仓库里零出现。
- 全部测试通过，数量与上一阶段一致。
- 文档目录树与实际结构一致。

## 不在范围

- 测试目标的重划（十四份测引擎的测试该不该独立成一个目标）。这是测试组织问题，留给后续；本次只改名字。

## Answer

Status: resolved

**提交**：`492c153`（源码 + 测试 + 示例 + `Package.swift`）、`7da12b3`（文档 + `GLOSSARY.md`）。
分支 `ticket/09-rename-to-spoolos`，基线 `fa17f60`。

### 做了什么

- `git mv` 三处：`Sources/SpoolKit` → `Sources/SpoolOS`（23 个文件，含 `Models/`、`OS/`、`WindowManager/`）、
  `Tests/SpoolKitTests` → `Tests/SpoolOSTests`（31 个文件）、门面 `Sources/SpoolOS/SpoolKit.swift` → `SpoolOS.swift`，
  连同里面的 `public enum SpoolKit` → `public enum SpoolOS`。
- 机械替换 `SpoolKit` → `SpoolOS`：`Sources/`、`Tests/`、`Examples/`、`Package.swift`。覆盖 69 处 `import SpoolKit`
  （源码 37、测试 31——16 条 `@testable` 加 15 条普通、示例 1）、门面枚举与全部 `SpoolKit.` 调用点、注释与文档里的
  `Sources/SpoolKit/...` 路径串（含测试文件头 `Traceability:` 段与源码 `Spec:` 行）。`GeometryAliases.swift` 里
  `SpoolSettings` 不含 `SpoolKit` 子串，未被替换误伤。
- `Package.swift`：产品名与目标名**同时**改成 `SpoolOS`（`.library(name: "SpoolOS", targets: ["SpoolOS"])` +
  `.target(name: "SpoolOS")`），四处依赖列表（`SpoolLuaConfig`、`SpoolCore`、`spool`、`OrcaLimitsExample`）与
  `.testTarget(name: "SpoolOSTests", dependencies: ["SpoolOS", …])` 同步。只改一个会让 `products` 指向不存在的目标。
- 文档：`README.md` 的代码结构树与 `docs/adr/0008` 正文里 `SpoolKit.findWindow(by:)` 那一行改到新名。
  实测 `docs/agents/*` 与 `docs/reference/*` 里从未出现旧名（`docs/agents/domain.md` 的目录树只画到 `Sources/`
  这一层），因此无需改动。README 的树顺带补成 `Sources/` 下实际的八个子目录（原文缺 `SpoolSettings/`
  与 `SpoolIPC/`，而它们自 ticket 07 起就在仓库里）。
- `GLOSSARY.md`：新增 §系统能力层（System Capability Layer），六个词条——层本身（`SpoolOS`）、
  `Desktop Reading`、`Window Writer`、`Stand-In Presenter`、`Diagnostics Reporting`、`Capture`；
  `Overflow Proxy Window` 与 `Parking / Offscreen Parking` 各补一句"属引擎层的四态渲染，不属系统能力层"。

### 与 ticket 原文的五条偏差

1. **出现次数以实测为准，不是 167 / 77。** 在 `fa17f60` 上实测：`SpoolKit` 出现 **132 次 / 78 个文件**
   （`git grep -n -- ':!.scratch'` 口径），含 `.scratch` 是 **157 次 / 87 个文件**。ticket 写的 167 / 77 来自
   ticket 08 合入之前的基线（见 `.scratch/architecture-reset/spec.md:226`），那时 `Sources/SpoolKit/` 下的
   配置目录与通信四件都还在。
2. **`.scratch/` 里 9 个文件的历史段落刻意保留，不改。** 决策稿点名的是 5 个：`spec.md:84`（决策原文
   "`SpoolKit` 这个名称消失"，改了这句就不成立）与 ticket 01–04 的 `## Answer`（已关闭 ticket 的取证记录，
   写的是当时的名字）；实测 `.scratch/` 还有 ticket 05–08 的 `## Answer` 里也在引用旧名（如 05 的
   `Sources/SpoolKit/OS/SystemCapture.swift`），同一理由一律保留。改这些等于篡改记录。因此"旧名字零出现"的准确表述是：
   **源码、测试、示例、构建清单、README 与 `docs/` 全部零命中；`.scratch/` 与 `GLOSSARY.md` 的禁令行除外。**
3. **`GLOSSARY.md` 的 `_避免_` 行保留旧名 1 处**（`:136`，`_避免_：基础库、SpoolKit、工具库`）。该列表的唯一职责
   是登记"这些名字以后别再叫"；删掉这条等于抹掉"旧模块名是禁用词"的记录，未来的读者读历史提交时会把名字
   引回来——正是本票要防的失效模式。这是仓库里唯一一处非历史的旧名。
4. **README 的代码结构树补了两行。** 原文只列四个 `Sources/` 子目录，缺 `SpoolSettings/` 与 `SpoolIPC/`——它们
   自 ticket 07 起就在仓库里。验收要求"文档目录树与实际结构一致"，改名顺手补齐，否则树继续与事实不符。
5. **删掉一条无用的依赖边**：`Package.swift` 里 `SpoolOS` 的目标依赖由
   `["SpoolSettings", "SpoolIPC"]` 改成 `["SpoolSettings"]`。`Sources/SpoolOS` 零处 `import SpoolIPC`
   （`git grep -n "SpoolIPC" Sources/SpoolOS` 零命中），这条边是 ticket 07 把 `IPCClient` 搬走时留下的声明，
   除了让构建图说谎之外没有任何作用。spec 明写能力层"零 Spool 协议依赖"，而本票验收要求依赖图与实际一致，
   所以删。别的目标一条未动：`SpoolApp`、`spool`、测试目标都仍在用 `SpoolIPC`，那是它们的真实依赖。
   `swift package describe` 现在报 `SpoolOS` 的 `Target dependencies: SpoolSettings`。

### 验证

- `git grep -n "SpoolKit" -- ':!.scratch' ':!GLOSSARY.md'` → **零命中**（源码、测试、示例、构建清单、README、
  `docs/` 全部干净）。
- `git grep -n "SpoolKit" -- ':!.scratch'` → 仅 `GLOSSARY.md:136` 那一条禁令。
- `git grep -n "SpoolKit"` → `.scratch/` 内的 ticket 01–08 与 `spec.md` 的历史段落，加本文件 `## Answer`
  （说明偏差时必然要写出旧名），加 `GLOSSARY.md:136`。
- `swift build` 通过，示例程序 `OrcaLimitsExample` 一并编过（`Build complete!`，无 error）。
- `swift test`：**330 条 / 29 套件全绿**，与上一阶段一致；测试声明数 **448**，未变（`pre-commit` 的计数钩子通过，
  未用 `--no-verify`）。
- 测试目录名是 `Tests/SpoolOSTests`；测试目标**没有**重划——把十四份测引擎的文件拆出去属于测试组织问题，
  本票明确排除。

### 六个模块的最终依赖图

```text
SpoolSettings   （零模块依赖；只 Foundation / CoreGraphics / Carbon）
SpoolIPC        （零模块依赖；只 Foundation）
CLua            （vendored C）

SpoolOS         → SpoolSettings
SpoolLuaConfig  → CLua, SpoolOS, SpoolSettings
SpoolCore       → SpoolOS, SpoolSettings

spool    (可执行) → SpoolCore, SpoolIPC, SpoolLuaConfig, SpoolOS, SpoolSettings
SpoolApp (可执行) → SpoolIPC
```

`SpoolCore` 不依赖 `SpoolIPC`、不依赖 `SpoolLuaConfig`、不依赖 `CLua`。`SpoolApp` 只依赖 `SpoolIPC`：

```text
Sources/
├── CLua/             vendored Lua 5.4.7
├── SpoolApp/         菜单栏应用（daemon 的通信客户端）
├── SpoolCore/        引擎
├── SpoolIPC/         本地通信协议、客户端与服务端骨架
├── SpoolLuaConfig/   配置求值与文件操作
├── SpoolOS/          系统能力层
├── SpoolSettings/    配置值类型
└── spool/            CLI 与守护进程
```

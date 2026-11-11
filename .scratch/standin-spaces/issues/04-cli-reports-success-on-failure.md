# 04 — 命令失败时 CLI 报成功

Status: resolved
Blocked by: —

Type: task

## 目标

`spool` 的 CLI 只在命令真的生效时报成功。

## 观察

我实测遇到过：五个窗口全部停在屏外、一条都召不回来，而 `spool rescue` 打印的是

    ✅ Rescued all offscreen parked windows to visible screen area.

同一时刻的 daemon 日志里是五条 `error` 级事件：

    window write refused | reason=Window with WindowID(8721) was not found. window=8721
    window write refused | reason=Window with WindowID(7110) was not found. window=7110

## 根因（链路，两处都改了才算修好）

1. **引擎不汇报结果。** `Sources/SpoolCore/Runtime/SafetyRestorer.swift:36-62` 的 `orphanRescue()` 对每个窗口调 `place(...)`；`place` 把失败收口成一条 `error` 诊断（`:81-94`），但**不把失败计数回给调用方**。所以 `TilingCoordinator.orphanRescue()`（转发给 `safety.orphanRescue()`）没有任何返回值可以表达"召回了几个、失败几个"。

2. **RPC 不看结果。** `Sources/spool/Server.swift:249-251`：

   case RPCMethod.rescue.rawValue:
       coordinator.orphanRescue()
       return RPCResponse.ok(id: request.id, data: .flat(["status": "rescued"]))

   不管召回成功与否，都返回 `status: "rescued"`。

3. **CLI 只读 `resp.success`。** `Sources/spool/main.swift:171-182` 的 `handleRescue()` 只要 `resp.success == true` 就打印那句 ✅。而 `success` 只表示"RPC 请求被处理了"，不表示"窗口真的动了"。

三条链上任何一条不修，用户看到的都还是假的成功。

## 范围

1. **`SafetyRestorer.orphanRescue()` 返回结果值**。新增一个小值类型（放 `Sources/SpoolCore/Runtime/`）：

   /// 一次孤儿召回的结果：动了几个、失败几个、总共检查了几个。
   struct RescueOutcome: Equatable, Sendable {
       let attempted: Int
       let moved: Int
       let refused: Int
   }

   `orphanRescue()` 逐个窗口计数：`place` 成功 → `moved += 1`；抛错 → `refused += 1`。这一步需要在 `place` 内部把成功/失败回传（现在是 `private func place`，改成返回 `Bool` 或让它 do/catch 后返回结果）。
2. **`TilingCoordinator.orphanRescue()` 转发返回值**，保持现有公开签名兼容（`@discardableResult`）。
3. **RPC 把结果放进载荷**：`Server.swift` 的 rescue 分支返回 `.object([...])`，含 `moved` / `refused` / `attempted`（数字用 `.number(Double(n))`，这是 07 号落地的 `RPCValue` 的能力，不再需要压成字符串）。
4. **CLI 按结果分支**：
   - `refused == 0` → 打印现有那句 ✅（附 `moved` 数量）。
   - `refused > 0` → 打印一句失败摘要（含 `moved` / `refused` / `attempted`），并以非零退出码结束。**不要**再说"Rescued all"。

## 测试

`Tests/SpoolOSTests/`，用现有假实现（`FakeWindowWriter.reject(_:)` 可注入失败）：

1. 五个窗口全部被拒绝 → `RescueOutcome` 是 `attempted=5, moved=0, refused=5`。
2. 两个成功、一个被拒绝 → `attempted=3, moved=2, refused=1`。
3. `refused == 0` 时 CLI 打印成功字样（这条测的是 CLI 的分支，需要把 `handleRescue` 的文案选择抽成一个纯函数，例如 `rescueSummary(for: RescueOutcome) -> (text: String, isFailure: Bool)`，然后直接测它，不必起真 daemon）。
4. RPC 载荷往返：`refused > 0` 时 `data["refused"]` 是 `.number(1)` 而不是字符串 `"1"`（沿用 07 号的 `RPCValue` 断言写法，用真实临时套接字）。

## 验收

- `grep -n "Rescued all offscreen" Sources/spool/main.swift` 仍然只有一处，且它在 `refused == 0` 分支里。
- `grep -n 'status": "rescued"' Sources/spool/Server.swift` 零命中（换成带计数的载荷）。
- 四条测试全绿；`swift test` 全绿且测试声明计数不下降。

## 不在范围

- 其余 CLI 命令的成功判定（`focus` / `retile` / `toggle` 等）。它们同样只信 `resp.success`，但那是同一类缺陷的另外几处，**先只修 `rescue` 这一条最短路径**，验证这套"引擎返回结果值 + RPC 带计数 + CLI 分支"的形状能不能推广，下一张再铺开。
- `Sources/spool/main.swift` 里那 73 处 `print` 的措辞风格。

## Answer

提交：`f11a7d5`（引擎返回值）、`625ff22`（RPC + CLI）、`c4633d3`（四条测试），都基于 `e0acd62`。
之后 `git merge` 了 `feature/standin-spaces`（01 号已完成的那条线），合后 `be3373c`。
收尾时 `1ac908c` 删掉 `RescueSummary.describe(_ outcome:)` 那个没有调用方的重载（命令行从载荷
里只拿到三个数字，构造不出 `RescueOutcome`），所以 `main.swift` 只调三参版本。

三处链路各改了什么：

1. **引擎回结果**（`Sources/SpoolCore/Runtime/SafetyRestorer.swift`）。
   `private func place` 从"报一条诊断就完事"改成 `@discardableResult ... -> Bool`：`try` 成功返回
   `true`，`catch` 里照旧 `diagnostics.writeRefused` 后返回 `false`。`orphanRescue()` 从
   `() -> Void` 改成 `@discardableResult -> RescueOutcome`，逐窗口数 `attempted` / `moved`，
   `refused = attempted - moved`。`attempted` 只数真的尝试过写入的窗口（屏外的那些），屏内窗口
   不算"试过"。`gracefulRestore()` 的对外签名仍是 `() -> Void`，内部那次 `place` 靠
   `@discardableResult` 忽略返回值 —— 行为不变。`RescueOutcome` 定义在同一个文件末尾，
   `public`（命令行的模块要读它），注释写明"为什么是三个数字而不是一个布尔"。
2. **转发**（`Sources/SpoolCore/TilingCoordinator.swift:472`）。`public func orphanRescue()` 改成
   `@discardableResult -> RescueOutcome`，原样返回 `safety.orphanRescue()`；`start()` 里那句
   调用点靠 `@discardableResult` 不变。
3. **RPC 载荷**（`Sources/spool/Server.swift:249`）。rescue 分支从
   `data: .flat(["status": "rescued"])` 换成 `.object`，含 `status` + `attempted` / `moved` /
   `refused` 三个 `.number`（`RPCValue` 在 07 号已经能传数字，不再压成字符串）。
4. **CLI 分支**（`Sources/spool/main.swift` 的 `handleRescue()` + 新建
   `Sources/SpoolCore/Runtime/RescueSummary.swift`）。文案与退出码的判定抽成纯函数
   `RescueSummary.describe(attempted:moved:refused:) -> Text(message:isFailure:)`，放在
   `SpoolCore`：测试目标依赖不了可执行目标（`Package.swift` 的 `SpoolOSTests` 依赖列表里没有
   `spool`）。三个分支：`refused == 0` → ✅ 并附 `moved`；`refused > 0` → ⚠️ "Rescue incomplete:
   moved N of M, K refused" + 日志查法，`isFailure: true`；`attempted == 0` → "Nothing to rescue"。
   `main.swift` 只留取值、打印与 `if summary.isFailure { exit(1) }`。载荷缺任何一个计数时按失败
   退出（"daemon 比这个 CLI 老"），不猜成功。

**后续修订（F1，`feature/standin-spaces` 评审后续）：** 载荷键从 `attempted` 改名为 `offscreen`，并新增
`scanned` 与 `unreadable`，`refused` 退出载荷（它是 `offscreen - moved`，线上只传独立量）；
`RescueSummary.describe` 的签名随之变成 `describe(scanned:offscreen:moved:unreadable:)`，多一条
"零个屏外窗口但有窗口读不到位置 → 失败"的分支。

这样改的理由正是本张要消灭的那类缺陷：`attempted` 只数读得到 frame 的屏外窗口，所以"零个屏外窗口"
既可能是真的没有，也可能是窗口都在而 Accessibility 一个位置都没答上来。后一种状态原先被报成
"Nothing to rescue"并退出 0——同一个数字线上叫 `attempted`、引擎里叫别的名字，只会让这条歧义在下一轮
改动里立刻分叉，所以键名跟着语义一起改。

验证：

- `swift test`：本 ticket 自己的三个提交上 **334 条 / 30 套件全绿**（基线 330 / 29）；合并
  `feature/standin-spaces` 之后 **338 条 / 32 套件全绿**。全程无 `--no-verify`。
- 测试声明计数：`e0acd62` 的 **448** → 本 ticket 提交 **452**（新增四条）→ 合 01 号后 **456**。
- `grep -n 'status": "rescued"' Sources/spool/Server.swift`：**零命中**（只剩
  `"status": .string("rescued")` 这一行，后面跟一个带计数的 `.object`；F1 之后是四个计数）。
- 四条测试（`Tests/SpoolOSTests/RescueTests.swift`，套件 `Rescue reports how many windows it moved`；
  第 3 条断言的是 `RescueSummary.describe` 的各条分支，不是 ticket 原文举例的接受
  `RescueOutcome` 的签名）：
  1. `five refused windows report offscreen 5, moved 0, refused 5`
  2. `two moved windows and one refusal report offscreen 3, moved 2, refused 1`
  3. `the CLI only says success when no write was refused`（四条分支各一组断言）
  4. `a rescue payload carries its counts as numbers through a real socket`（真实临时套接字，
     `unreadable` 是 `.number` 且 `stringValue == nil`）

  F1 追加两条（先红后绿）：`a window whose frame cannot be read is a failure, not nothing to rescue`
  与它的对照组 `windows that all read and all sit on screen still report nothing to rescue`。

### 一条与本 ticket 原文不符的验收（偏差）

原文写：`grep -n "Rescued all offscreen" Sources/spool/main.swift` 仍然只有一处，且它在
`refused == 0` 分支里。

按本实现那句话**搬到了 `SpoolCore`** 的 `RescueSummary.swift`（理由同上：`main.swift` 在可执行
目标里，测不到），所以实际验收改为：

- `grep -n "Rescued all offscreen" Sources/spool/main.swift` → **零命中**；
- `grep -n "Rescued all offscreen" Sources/SpoolCore/Runtime/RescueSummary.swift` → **一处**，
  且只在"屏外窗口全部都回来了"那条返回路径（`offscreen > 0` 且 `moved == offscreen`）上产生；
  第 3 条测试的 `!partial.message.contains("Rescued all")` 与 `hasPrefix("⚠️")` 两条断言把
  "失败分支不许出现它"钉住了。

### 遗留

- 真机未验证：本次只跑了自动化测试，没有对着真 daemon 跑 `spool rescue` 看那句 ⚠️ 与实际退出码。
  01 号的经验说明窗口行为的真机证据不能由自动化测试推定，这条同样留给真机复测。
- "旧 CLI + 新 daemon" / "新 CLI + 旧 daemon" 的版本错配只处理了一半：新 CLI 遇到没有计数的
  旧载荷会报失败退出（已做），旧 CLI 遇到新载荷仍只看 `resp.success`（不在范围）。
- 其余命令（`focus` / `retile` / `toggle` / `move` / `resize` / `swap` 等）的成功判定照旧只信
  `resp.success`，同一类缺陷还在那几处，按 ticket 的"不在范围"留给下一张。

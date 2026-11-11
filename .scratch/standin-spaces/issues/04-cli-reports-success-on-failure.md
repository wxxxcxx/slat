# 04 — 命令失败时 CLI 报成功

Status: ready-for-agent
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

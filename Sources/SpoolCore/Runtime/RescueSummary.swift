/// 一次召回的文案与退出码判定：纯函数。
///
/// 放在引擎里而不是 `main.swift`，是因为测试目标依赖不了可执行目标，而"召回失败时不许报成功"
/// 正是最该有测试的那一条。文案本身属于命令行，但它是对引擎返回值的解释，所以解释权也留在
/// 引擎这边：两边各写一份措辞，迟早会一份说"全部回来了"、一份说"有几个被拒"。
///
/// 退出码只有两种：只要有一次写入被拒，命令就是失败的。`success` 只说明 RPC 被处理了，
/// 而窗口有没有真的回到用户眼前，只有这里知道。
public enum RescueSummary {

    /// 一行要打印的文字，加上"这条命令算不算失败"。
    public struct Text: Equatable, Sendable {
        public let message: String
        public let isFailure: Bool

        public init(message: String, isFailure: Bool) {
            self.message = message
            self.isFailure = isFailure
        }
    }

    /// 从三个计数选文案。
    ///
    /// 三个显式计数、不收 `RescueOutcome`：命令行的模块不必构造引擎内部的值类型，
    /// 从这个载荷字段直接取值就够了。
    public static func describe(attempted: Int, moved: Int, refused: Int) -> Text {
        if refused > 0 {
            // 有一个没回来就不许说"全回来了"：用户下一步要去查日志，所以要顺手给出查法。
            return Text(
                message: "⚠️ Rescue incomplete: moved \(moved) of \(attempted), \(refused) refused "
                    + "(see `log show --predicate 'subsystem == \"com.spool\"'`)",
                isFailure: true
            )
        }
        if attempted == 0 {
            // 没有屏外窗口：命令成功了，但不能说"召回了 N 个" —— 那会让用户去找 N 在哪。
            return Text(
                message: "Nothing to rescue: no window was parked offscreen.",
                isFailure: false
            )
        }
        return Text(
            message: "✅ Rescued all offscreen parked windows to visible screen area. "
                + "Moved \(moved) window(s).",
            isFailure: false
        )
    }

    /// 引擎侧调用方的便利入口。
    public static func describe(_ outcome: RescueOutcome) -> Text {
        describe(attempted: outcome.attempted, moved: outcome.moved, refused: outcome.refused)
    }
}

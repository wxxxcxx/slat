import Testing
import AppKit
import SpoolOS
@testable import SpoolCore

/// 替身窗口的窗口级属性：会不会被 Mission Control 铺排进去、会不会被系统搬去别的 Space。
///
/// 这两件事只存在于窗口的 `collectionBehavior` 里，读一个刚构造的窗口就能断言，不需要真的显示它。
/// 真机效果（按 F3 看铺排）无法自动化，见 ticket 的 `## Answer`。
///
/// Tracing:
/// - `Sources/SpoolCore/UI/OverflowProxyWindow.swift` — `collectionBehavior` 的设置点。
/// - `.scratch/standin-spaces/issues/01-standin-hidden-from-mission-control.md` — 测试一节。
@Suite("Stand-in windows stay out of Mission Control")
struct StandInWindowBehaviorTests {

    /// 一个不存在的进程号：`loadAppIcon()` 会拿到 nil，图标留空，与属性断言无关。
    private static let absentPID: ProcessID = 999_999

    @Test("a stand-in window is transient and never managed by the system")
    @MainActor
    func standInWindowIsTransientAndNotManaged() {
        let window = OverflowProxyWindow(windowID: 5_500_001, pid: Self.absentPID)

        // `.transient` 才是"不进 Mission Control"的那一位；缺了它，`.normal` 级别的窗口默认落到
        // `.managed`，于是被铺排进 Mission Control，也会被系统搬去别的 Space。
        #expect(window.collectionBehavior.contains(.transient))
        #expect(!window.collectionBehavior.contains(.managed))
    }

    @Test("a stand-in window belongs to one Space, not all of them")
    @MainActor
    func standInWindowDoesNotJoinAllSpaces() {
        let window = OverflowProxyWindow(windowID: 5_500_002, pid: Self.absentPID)

        // 替身替的是一个 Space 上的真实窗口，跨 Space 出现等于在错的 Space 上冒充它。
        #expect(!window.collectionBehavior.contains(.canJoinAllSpaces))
    }
}

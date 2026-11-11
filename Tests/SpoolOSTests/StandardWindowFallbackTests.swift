import Testing
import Foundation
@testable import SpoolOS

/// 标准窗口过滤的退回分支：可访问性读不到子角色时，过滤器凭什么判断。
///
/// 这里测的是"证据不足时的行为"，所以每个用例都用构造值，不开真窗口也不碰可访问性。
/// 缺陷的形状是：子角色与 AX 矩形来自同一次 `AXWindows` 查询，`resolveAXElement` 返回 nil
/// 就两者都是 nil，而旧退回分支要求 AX 矩形 > 50——"读不到"因此被当成"尺寸不合格"，
/// 窗口必然被丢。
///
/// 追踪：
/// - `Sources/SpoolOS/WindowManager/WindowEnumerator.swift` — `isStandardWindow`、`filtered`。
/// - `.scratch/standin-spaces/issues/02-startup-does-not-tile.md` — 验收清单。
@Suite("Standard window fallback without Accessibility")
struct StandardWindowFallbackTests {

    /// 一个 WindowServer 元数据齐备、但没有任何 AX 句柄的窗口：AX 子角色与 AX 矩形都读不到。
    private static func window(
        layer: WindowLayer = .normal,
        cgBounds: Rect? = Rect(x: 0, y: 0, width: 900, height: 600)
    ) -> Window {
        Window(
            id: WindowID(23_001),
            pid: ProcessID(999),
            appName: "Synthetic",
            layer: layer,
            isOnScreen: true,
            snapshot: nil,
            cgBounds: cgBounds
        )
    }

    // MARK: - 退回分支

    @Test("an unreadable subrole falls back to the layer, not to an AX size")
    func unreadableSubroleUsesLayerAlone() {
        // 连 cgBounds 也留空：证明退回分支此刻不看任何尺寸。
        #expect(WindowEnumerator.isStandardWindow(Self.window(cgBounds: nil), axSubrole: nil))
    }

    @Test("a non-normal layer is still refused when the subrole is unreadable")
    func unreadableSubroleStillRefusesLayer() {
        #expect(WindowEnumerator.isStandardWindow(Self.window(layer: .floating), axSubrole: nil) == false)
        #expect(WindowEnumerator.isStandardWindow(Self.window(layer: .desktop), axSubrole: nil) == false)
    }

    @Test("a readable subrole still decides on its own")
    func readableSubroleDecides() {
        // 读得到的时候深退分支不参与：对话框不能因为退回放宽而被收进来。
        #expect(WindowEnumerator.isStandardWindow(Self.window(), axSubrole: "AXDialog") == false)
        #expect(WindowEnumerator.isStandardWindow(Self.window(), axSubrole: "AXStandardWindow"))
    }

    // MARK: - 走一遍过滤器

    @Test("standardVisible admits an on-screen window whose subrole cannot be read")
    func filterAdmitsUnreadableWindow() {
        // 缺陷本体：改动之前这条断言拿到的是 nil，于是启动后树里没有任何窗口。
        let window = Self.window()
        #expect(WindowEnumerator.filtered(window, filter: .standardVisible, axElement: nil) != nil)
    }

    @Test("the size floor still drops a thin strip the fallback would admit")
    func floorStillGuardsTheFallback() {
        // 退回分支放宽的对象是"证据不足"，不是"尺寸不合格"：Orca 那条 1470x32 的条带仍然进不来，
        // 因为 minimumSize 读的是 cgBounds（WindowServer 自己的事实）。
        let strip = Self.window(cgBounds: Rect(x: 0, y: 33, width: 1470, height: 32))
        #expect(WindowEnumerator.isStandardWindow(strip, axSubrole: nil))
        #expect(
            WindowEnumerator.filtered(strip, filter: .standardVisible, axElement: nil) == nil,
            "the floor, not the subrole fallback, is what keeps a 32pt strip out"
        )
    }

    @Test("the filter still refuses a non-normal window with no AX handle")
    func filterRefusesNonNormalLayer() {
        #expect(
            WindowEnumerator.filtered(Self.window(layer: .floating), filter: .standardVisible, axElement: nil) == nil
        )
    }
}

import Foundation
import SpoolKit

/// 点击命中的唯一规则：指针先必须落在布局所用的那块显示器上，再看它落在哪个叶容器的矩形里。
///
/// 命中与布局共用同一个 `ScreenGeometry`，所以不会出现"布局按主屏算、点击按屏列表第一块翻转"
/// 的分歧。函数不碰 AppKit：指针已经是引擎坐标，显示器也由调用方显式传入，因此可以直接用
/// 构造值测试。
enum ClickHitTest {

    /// 返回点击命中的叶节点 ID；点在目标显示器之外或没有容器命中时返回 `nil`。
    ///
    /// `layouts` 必须是叶容器到矩形的映射，不能包含 split 容器：split 的矩形包住它的子叶，
    /// 若一起参与匹配，命中的会是父容器而不是用户看到的窗口。
    static func hit(point: Point, on display: DisplayInfo, layouts: [UUID: Rect]) -> UUID? {
        guard display.frame.contains(point) else { return nil }
        return layouts.first(where: { $0.value.contains(point) })?.key
    }
}

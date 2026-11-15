import Foundation
import SpoolOS
import SpoolCore

/// 假的桌面读数：返回预设的窗口事实与限制，并把每次读取写进共用事件日志。
///
/// 它同时持有一份"当前实时状态"，因为布局流程在写入之后会重新读回窗口位置来判断要不要再写一次。
/// 假写入通过 `setFrame` 更新这份状态，于是两趟布局之间窗口真的"动过"，而不是永远停在预设值上。
final class FakeDesktop: DesktopReading, @unchecked Sendable {

    private let lock = NSLock()
    private var entries: [WindowID: LiveWindow] = [:]
    private var limitsByWindow: [WindowID: WindowLimits] = [:]
    private var listedWindows: [Window] = []
    private var focusedID: WindowID?
    private var activeSpaceOverride: SpaceID?
    private var clampedFrames: [WindowID: Rect] = [:]
    private var unreadableFrames: Set<WindowID> = []
    private var unresolvedLiveWindows: Set<WindowID> = []
    private var spaceIDsByWindow: [WindowID: [SpaceID]] = [:]
    private var displayList: [DisplayInfo] = []
    private var pointer: Point = .zero
    private var windowOrder: [WindowID] = []

    let log: OrderedEventLog

    init(log: OrderedEventLog) {
        self.log = log
    }

    /// 预设一个活窗口及其尺寸限制。
    func insert(_ window: LiveWindow, limits: WindowLimits = .unconstrained) {
        lock.lock()
        defer { lock.unlock() }
        entries[window.id] = window
        limitsByWindow[window.id] = limits
        listedWindows.append(window.facts)
        if spaceIDsByWindow[window.id] == nil {
            let current = displayList.first(where: \.isActive)?.currentSpace
                ?? displayList.first?.currentSpace
                ?? SpaceID(1)
            spaceIDsByWindow[window.id] = [current]
        }
    }

    /// Replaces the size limits later reported for one window.
    func setLimits(_ limits: WindowLimits, for windowID: WindowID) {
        lock.lock()
        defer { lock.unlock() }
        limitsByWindow[windowID] = limits
    }

    /// 模拟窗口被系统关掉：不再出现在任何枚举里，但读取单个窗口仍会得到旧事实。
    ///
    /// 这样"树里还握着它，系统已经不列它了"这个不变量破裂的分支才能被推到，而布局读到的
    /// `LiveWindow` 仍是关闭前那一份。
    func close(_ windowID: WindowID) {
        lock.lock()
        defer { lock.unlock() }
        listedWindows.removeAll { $0.id == windowID }
    }

    /// 模拟外力把窗口挪走（用户拖标题栏、应用自己调整大小）。
    func moveExternally(_ windowID: WindowID, to frame: Rect) {
        lock.lock()
        defer { lock.unlock() }
        guard let current = entries[windowID] else { return }
        entries[windowID] = current.withFrame(frame)
        refreshListedBounds(for: windowID, to: frame)
    }

    /// 假写入落点：写入成功后真实窗口确实在新位置，下一次读数会看到它。
    ///
    /// 被 `clampFrame(_:to:)` 指定的窗口例外：写入照样成功，但真实窗口停在被夹住的那个矩形上，
    /// 用来模拟系统夹住一次合法尺寸写入。
    func setFrame(_ frame: Rect, for windowID: WindowID) {
        lock.lock()
        defer { lock.unlock() }
        guard let current = entries[windowID] else { return }
        let landed = clampedFrames[windowID] ?? frame
        entries[windowID] = current.withFrame(landed)
        refreshListedBounds(for: windowID, to: landed)
    }

    /// 让枚举出来的 `Window` 事实跟着窗口的实际位置走。
    ///
    /// 真机上 `kCGWindowBounds` 就是窗口**现在**的矩形，所以外部移动与假写入之后它必须一起变。
    /// 早先这个假实现只更新 `LiveWindow`，枚举结果永远停在 `insert` 时那一刻——于是"按枚举到的
    /// 几何判屏外"这条路径在测试里根本推不到，读到的全是过期矩形。调用方必须已持锁。
    private func refreshListedBounds(for windowID: WindowID, to frame: Rect) {
        guard let index = listedWindows.firstIndex(where: { $0.id == windowID }) else { return }
        let old = listedWindows[index]
        listedWindows[index] = Window(
            id: old.id,
            pid: old.pid,
            appName: old.appName,
            layer: old.layer,
            isOnScreen: old.isOnScreen,
            snapshot: old.snapshot,
            cgBounds: frame
        )
    }

    /// 让系统把这一窗口的每一次尺寸写入都夹到 `frame`：写入算成功，读回来的却是被夹住的那个矩形。
    func clampFrame(_ windowID: WindowID, to frame: Rect) {
        lock.lock()
        defer { lock.unlock() }
        clampedFrames[windowID] = frame
    }

    /// 解除预设的夹帧，让下一次写入按请求落位。
    func clearClampedFrame(_ windowID: WindowID) {
        lock.lock()
        defer { lock.unlock() }
        clampedFrames.removeValue(forKey: windowID)
    }

    /// 改掉这一窗口之后报出的子角色，其它读数不变。
    ///
    /// 用来推「AX 后来才答得上来它是什么」这条真实路径：`standardVisible` 与分类器都会随子角色改变
    /// 判断，而窗口标识、矩形、进程都不该跟着变。
    func setSubrole(_ subrole: String?, for windowID: WindowID) {
        lock.lock()
        defer { lock.unlock() }
        guard let current = entries[windowID] else { return }
        entries[windowID] = current.withSubrole(subrole)
    }

    /// 让 Accessibility 读不到这一窗口的矩形：之后的 `window(_:)` 都返回 `frame == nil`。
    ///
    /// 读不到不是"没有窗口"——窗口本身仍在，只是它现在答不出自己在哪。布局必须区分这两种情况。
    func makeFrameUnreadable(_ windowID: WindowID) {
        lock.lock()
        defer { lock.unlock() }
        unreadableFrames.insert(windowID)
    }

    /// 让这一窗口变成"系统根本不让碰"的辅助面：读不到矩形，位置也不可写。
    ///
    /// 复现的是真机上那批常驻屏外的系统辅助面（`AutoFill`、`Open and Save Panel Service`、
    /// `CursorUIViewService`）：`kCGWindowBounds` 能被枚举到，但 `AXWindows` 里没有它们，于是
    /// `WindowEnumerator.liveWindow(from:)` 拿到的 element 是 nil——矩形、标题、子角色全为 nil，
    /// `isMovable` 为假。窗口确实在屏外，却没有任何手段能让它移动。
    ///
    /// 两个读数一起改，是因为它们在生产读取里是同一个原因的两个结果：不是"读不到位置但能移动"，
    /// 也不是"能移动但读不到位置"。分开模拟会让测试通过在一个真机上不存在的组合上。
    func makeUnaddressable(_ windowID: WindowID) {
        lock.lock()
        defer { lock.unlock() }
        unreadableFrames.insert(windowID)
        guard let current = entries[windowID] else { return }
        entries[windowID] = current.withMovable(false)
    }

    /// 模拟 AX 已解析不到这个窗口，但 CGWindowList 仍然把它列为 open。
    func setLiveWindowUnavailable(_ unavailable: Bool, for windowID: WindowID) {
        lock.lock()
        defer { lock.unlock() }
        if unavailable {
            unresolvedLiveWindows.insert(windowID)
        } else {
            unresolvedLiveWindows.remove(windowID)
        }
    }

    /// 预设 WindowServer 报告的窗口 Space 归属。
    func setSpaces(_ spaceIDs: [SpaceID], for windowID: WindowID) {
        lock.lock()
        defer { lock.unlock() }
        spaceIDsByWindow[windowID] = spaceIDs
    }

    /// 让 Accessibility 重新读到这一窗口的矩形。
    func makeFrameReadable(_ windowID: WindowID) {
        lock.lock()
        defer { lock.unlock() }
        unreadableFrames.remove(windowID)
    }

    /// 改掉窗口的 on-screen 事实，其它读数不变。
    func setOnScreen(_ onScreen: Bool, for windowID: WindowID) {
        lock.lock()
        defer { lock.unlock() }
        guard let current = entries[windowID] else { return }
        entries[windowID] = current.withOnScreen(onScreen)
        if let index = listedWindows.firstIndex(where: { $0.id == windowID }) {
            let old = listedWindows[index]
            listedWindows[index] = Window(
                id: old.id,
                pid: old.pid,
                appName: old.appName,
                layer: old.layer,
                isOnScreen: onScreen,
                snapshot: old.snapshot,
                cgBounds: old.cgBounds
            )
        }
    }

    /// 改掉这一窗口的最小化状态，其它读数不变。
    func setMinimized(_ minimized: Bool, for windowID: WindowID) {
        lock.lock()
        defer { lock.unlock() }
        guard let current = entries[windowID] else { return }
        entries[windowID] = current.withMinimized(minimized)
    }

    /// 改掉这一窗口所属应用的隐藏状态（Cmd+H），其它读数不变。
    ///
    /// 生产路径上这个事实由读数侧从 `NSRunningApplication` 取（`WindowEnumerator.liveWindow(from:)`）；
    /// 假读数从同一条路径给出它，于是"隐藏应用不救"这条判据可以脱离真实进程被推到。
    func setHidden(_ hidden: Bool, for windowID: WindowID) {
        lock.lock()
        defer { lock.unlock() }
        guard let current = entries[windowID] else { return }
        entries[windowID] = current.withHidden(hidden)
    }

    func setFocused(_ windowID: WindowID?) {
        lock.lock()
        defer { lock.unlock() }
        focusedID = windowID
    }

    /// Lets a test make the legacy global active-Space read disagree with the active display's current Space.
    func setActiveSpaceOverride(_ spaceID: SpaceID?) {
        lock.lock()
        defer { lock.unlock() }
        activeSpaceOverride = spaceID
    }

    /// 预设显示器列表。引擎只从这里知道"哪块屏"，测试用活动标记决定目标。
    func setDisplays(_ displays: [DisplayInfo]) {
        lock.lock()
        defer { lock.unlock() }
        displayList = displays
    }

    /// 预设系统指针位置，已经是引擎坐标系（左上原点、Y 向下）。
    func setPointerLocation(_ point: Point) {
        lock.lock()
        defer { lock.unlock() }
        pointer = point
    }

    /// 预设 WindowServer 在任意点下返回的层序，顺序从前到后。
    ///
    /// 层序读取的职责是报告事实，不替调用方筛成员；因此这里原样返回，由引擎按当前树做筛选。
    func setWindowOrder(_ windowIDs: [WindowID]) {
        lock.lock()
        defer { lock.unlock() }
        windowOrder = windowIDs
    }

    // MARK: - DesktopReading

    func windows(filter: WindowFilterOptions, on display: DisplayID?) -> [Window] {
        log.record(.read(.init(kind: .windows)))
        lock.lock()
        defer { lock.unlock() }

        return listedWindows.filter { window in
            if filter.onScreenOnly && !window.isOnScreen { return false }
            if filter.excludesOwnProcessWindows,
               window.pid.rawValue == ProcessInfo.processInfo.processIdentifier {
                return false
            }
            if filter.standardWindowsOnly,
               entries[window.id]?.subrole != "AXStandardWindow" {
                return false
            }
            if let minimum = filter.minimumSize {
                let bounds = window.cgBounds ?? entries[window.id]?.frame
                guard let bounds,
                      bounds.width >= minimum.width,
                      bounds.height >= minimum.height else { return false }
            }
            return true
        }
    }

    func window(_ windowID: WindowID) -> LiveWindow? {
        log.record(.read(.init(kind: .window(windowID))))
        lock.lock()
        defer { lock.unlock() }
        guard let entry = entries[windowID], !unresolvedLiveWindows.contains(windowID) else { return nil }
        return unreadableFrames.contains(windowID) ? entry.withFrame(nil) : entry
    }

    /// Records batch reads so layout tests can prove a hot path did not fall back to per-window AX reads.
    private(set) var liveWindowBatchRequests: [[WindowID]] = []

    func liveWindows(_ windowIDs: [WindowID]) -> [WindowID: LiveWindow] {
        lock.lock()
        liveWindowBatchRequests.append(windowIDs)
        var result: [WindowID: LiveWindow] = [:]
        for windowID in windowIDs {
            guard let entry = entries[windowID], !unresolvedLiveWindows.contains(windowID) else { continue }
            result[windowID] = unreadableFrames.contains(windowID) ? entry.withFrame(nil) : entry
        }
        lock.unlock()
        return result
    }

    func windowIDs(at point: Point) -> [WindowID] {
        log.record(.read(.init(kind: .windowIDs(point))))
        lock.lock()
        defer { lock.unlock() }
        return windowOrder
    }

    func limits(of windowID: WindowID) -> WindowLimits {
        log.record(.read(.init(kind: .limits(windowID))))
        lock.lock()
        defer { lock.unlock() }
        return limitsByWindow[windowID] ?? .unconstrained
    }

    func focusedWindow() -> LiveWindow? {
        log.record(.read(.init(kind: .focusedWindow)))
        lock.lock()
        defer { lock.unlock() }
        guard let focusedID else { return nil }
        return entries[focusedID]
    }

    // MARK: - Displays and Spaces

    func displays() -> [DisplayInfo] {
        log.record(.read(.init(kind: .displays)))
        lock.lock()
        defer { lock.unlock() }
        return displayList
    }

    func spaces(on display: DisplayID) -> [SpaceID] {
        log.record(.read(.init(kind: .spaces(display))))
        lock.lock()
        defer { lock.unlock() }
        return displayList.first(where: { $0.id == display })?.spaces ?? []
    }

    func currentSpace(on display: DisplayID) -> SpaceID? {
        log.record(.read(.init(kind: .currentSpace(display))))
        lock.lock()
        defer { lock.unlock() }
        return displayList.first(where: { $0.id == display })?.currentSpace
    }

    func menuBarHeight(on display: DisplayID) -> Double? {
        log.record(.read(.init(kind: .menuBarHeight(display))))
        lock.lock()
        defer { lock.unlock() }
        return displayList.first(where: { $0.id == display })?.menuBarHeight
    }

    func activeSpace() -> SpaceID {
        log.record(.read(.init(kind: .activeSpace)))
        lock.lock()
        defer { lock.unlock() }
        return activeSpaceOverride
            ?? displayList.first(where: { $0.isActive })?.currentSpace
            ?? SpaceID(1)
    }

    func spaces(ofWindow windowID: WindowID) -> [SpaceID] {
        log.record(.read(.init(kind: .spacesOfWindow(windowID))))
        lock.lock()
        defer { lock.unlock() }
        return spaceIDsByWindow[windowID] ?? []
    }

    private(set) var spaceBatchRequests: [[WindowID]] = []

    func spaces(ofWindows windowIDs: [WindowID]) -> [WindowID: [SpaceID]] {
        lock.lock()
        spaceBatchRequests.append(windowIDs)
        defer { lock.unlock() }
        return Dictionary(uniqueKeysWithValues: windowIDs.map { ($0, spaceIDsByWindow[$0] ?? []) })
    }

    func pointerLocation() -> Point {
        log.record(.read(.init(kind: .pointerLocation)))
        lock.lock()
        defer { lock.unlock() }
        return pointer
    }

    func switchSpace(to space: SpaceID, on display: DisplayID) -> SpaceSwitchOutcome {
        let outcome = SpaceSwitchOutcome.unsupported
        log.record(.spaceSwitch(.init(target: space, display: display, outcome: outcome)))
        return outcome
    }
}

/// 假的窗口写入：记录每次请求，并可对指定窗口注入失败。
final class FakeWindowWriter: WindowWriting, @unchecked Sendable {

    enum FakeWriteError: Error, Equatable {
        case refused
    }

    private let lock = NSLock()
    private let desktop: FakeDesktop
    private var rejected: Set<WindowID> = []
    private var ignoringOrigin: Set<WindowID> = []
    private let log: OrderedEventLog
    var onNextPlace: (() -> Void)?

    init(log: OrderedEventLog, desktop: FakeDesktop) {
        self.log = log
        self.desktop = desktop
    }

    /// 让这个窗口的下一次写入被系统拒绝。
    func reject(_ windowID: WindowID) {
        lock.lock()
        defer { lock.unlock() }
        rejected.insert(windowID)
    }

    /// 让这个窗口的写入只改尺寸、不动原点：模拟"写入被接受、但只生效了一半"。
    ///
    /// 这不是杜撰的失败形态，而是 09 号票在真机上测到的那个：一次尺寸写入会把窗口原点弹回
    /// 缩放前的位置，于是写入全都返回成功、尺寸到了、原点没到。假实现必须能复现它，
    /// 否则"写入侧是否校验原点"这条接缝就没有测试能推到。
    func ignoreOrigin(_ windowID: WindowID) {
        lock.lock()
        defer { lock.unlock() }
        ignoringOrigin.insert(windowID)
    }

    /// 撤销 `ignoreOrigin`，让后续写入像真的一样连原点一起落。
    func honorOrigin(_ windowID: WindowID) {
        lock.lock()
        defer { lock.unlock() }
        ignoringOrigin.remove(windowID)
    }

    func place(_ windowID: WindowID, at frame: Rect, clamping: Bool) throws {
        let action = onNextPlace
        onNextPlace = nil
        action?()
        try record(.place, windowID: windowID, frame: frame)
    }

    func placeDuringInteractiveResize(_ windowID: WindowID, at frame: Rect, clamping: Bool) throws {
        try record(.interactivePlace, windowID: windowID, frame: frame)
    }

    func park(_ windowID: WindowID, at frame: Rect) throws {
        try record(.park, windowID: windowID, frame: frame)
    }

    func raise(_ windowID: WindowID) throws {
        try record(.raise, windowID: windowID, frame: nil)
    }

    func activate(_ windowID: WindowID) throws {
        try record(.activate, windowID: windowID, frame: nil)
    }

    func minimize(_ windowID: WindowID) throws {
        try record(.minimize, windowID: windowID, frame: nil)
    }

    private func record(
        _ kind: OrderedEventLog.WriteEvent.Kind,
        windowID: WindowID,
        frame: Rect?
    ) throws {
        log.record(.write(.init(kind: kind, windowID: windowID, frame: frame)))

        lock.lock()
        let isRejected = rejected.contains(windowID)
        let dropsOrigin = ignoringOrigin.contains(windowID)
        lock.unlock()
        if isRejected {
            throw FakeWriteError.refused
        }
        if let frame {
            // 只改尺寸时保留当前原点：读回来的位置会与目标不符，而写入本身照样"成功"。
            if dropsOrigin, let current = desktop.window(windowID)?.frame {
                desktop.setFrame(
                    Rect(origin: current.origin, size: frame.size),
                    for: windowID
                )
            } else {
                desktop.setFrame(frame, for: windowID)
            }
        }
    }
}

/// 假的诊断报告：把事件收进共用日志，供断言级别与字段。
///
/// `enabledLevels` 让测试拨动"哪些级别会被处理"，从而断言 `debug` 的短路是真的短路：调用点在级别
/// 关掉时一条都不该产生。
final class FakeDiagnostics: DiagnosticsReporting, @unchecked Sendable {

    private let log: OrderedEventLog

    /// 默认全开，测试要验"关掉 debug 就不产生"时从中移除 `debug`。
    var enabledLevels: Set<DiagnosticLevel> = Set(DiagnosticLevel.allCases)

    init(log: OrderedEventLog) {
        self.log = log
    }

    func isEnabled(_ level: DiagnosticLevel) -> Bool {
        enabledLevels.contains(level)
    }

    func report(_ event: DiagnosticEvent) {
        log.record(.diagnostic(event))
    }
}

/// 假的截图：按窗口返回预设结果，并把每次请求及其结果写进共用事件日志。
///
/// 它不碰屏幕，所以"拍到了"与"没有权限"这两条分支都能被测试直接推到。两种结果都记进日志，
/// 因为引擎对它们的反应不同（更新替身内容 vs 降级成纯图标），只记"截过图"看不出差别。
final class FakeCapture: Capture, @unchecked Sendable {

    private let lock = NSLock()
    private var outcomes: [WindowID: Result<WindowScreenshot, CaptureFailure>] = [:]
    private let log: OrderedEventLog

    init(log: OrderedEventLog) {
        self.log = log
    }

    /// 让这个窗口的截图成功，返回预设的帧。
    func succeed(_ windowID: WindowID, with screenshot: WindowScreenshot) {
        lock.lock()
        defer { lock.unlock() }
        outcomes[windowID] = .success(screenshot)
    }

    /// 让这个窗口的截图失败，带预设的原因。
    func fail(_ windowID: WindowID, with failure: CaptureFailure) {
        lock.lock()
        defer { lock.unlock() }
        outcomes[windowID] = .failure(failure)
    }

    func capture(windowID: WindowID) throws -> WindowScreenshot {
        lock.lock()
        // 没有预设过的窗口按"窗口已消失"处理：真实实现在这种情况下也拿不到帧。
        let outcome = outcomes[windowID] ?? .failure(.unavailable("no canned outcome"))
        lock.unlock()

        switch outcome {
        case .success(let screenshot):
            log.record(.capture(.init(windowID: windowID, outcome: .ok)))
            return screenshot
        case .failure(let failure):
            log.record(.capture(.init(windowID: windowID, outcome: .failed(failure))))
            throw failure
        }
    }
}

/// 假的替身呈现：把每次呈现与销毁写进共用事件日志，并记住当前立在场上的替身。
///
/// 它不做任何建窗动作——四态判定与呈现的关系有没有表达清楚，从"谁被要求在什么矩形上显示什么"
/// 就能看出来，不需要真的窗口。
@MainActor
final class FakeStandInPresenter: StandInPresenter {

    private let log: OrderedEventLog
    /// 当前立在场上的替身，按最近一次呈现的矩形索引。
    private(set) var presented: [StandIn: Rect] = [:]

    init(log: OrderedEventLog) {
        self.log = log
    }

    func present(standIn: StandIn, at rect: Rect, showing content: StandInContent) {
        presented[standIn] = rect
        log.record(.standIn(.init(kind: .present(content), windowID: standIn, frame: rect)))
    }

    func dismiss(for standIn: StandIn) {
        presented.removeValue(forKey: standIn)
        log.record(.standIn(.init(kind: .dismiss, windowID: standIn, frame: nil)))
    }
}

extension LiveWindow {
    /// 只换子角色，其它读数保持不变。假桌面用它模拟「AX 后来才答得出这是什么窗口」。
    func withSubrole(_ subrole: String?) -> LiveWindow {
        LiveWindow(
            facts: facts,
            frame: frame,
            title: title,
            subrole: subrole,
            isMovable: isMovable,
            isResizable: isResizable,
            isMinimized: isMinimized,
            isFullScreen: isFullScreen,
            isHidden: isHidden
        )
    }

    /// 只换矩形，其它读数保持不变。假桌面用它模拟外力移动。
    func withFrame(_ frame: Rect?) -> LiveWindow {
        LiveWindow(
            facts: facts,
            frame: frame,
            title: title,
            subrole: subrole,
            isMovable: isMovable,
            isResizable: isResizable,
            isMinimized: isMinimized,
            isFullScreen: isFullScreen,
            isHidden: isHidden
        )
    }

    /// 只换"位置可写"，其它读数保持不变。假桌面用它模拟停在屏外的系统辅助面。
    func withMovable(_ movable: Bool) -> LiveWindow {
        LiveWindow(
            facts: facts,
            frame: frame,
            title: title,
            subrole: subrole,
            isMovable: movable,
            isResizable: isResizable,
            isMinimized: isMinimized,
            isFullScreen: isFullScreen,
            isHidden: isHidden
        )
    }

    /// 只换 on-screen 事实，其它读数保持不变。
    func withOnScreen(_ onScreen: Bool) -> LiveWindow {
        let newFacts = Window(
            id: facts.id,
            pid: facts.pid,
            appName: facts.appName,
            layer: facts.layer,
            isOnScreen: onScreen,
            snapshot: facts.snapshot,
            cgBounds: facts.cgBounds
        )
        return LiveWindow(
            facts: newFacts,
            frame: frame,
            title: title,
            subrole: subrole,
            isMovable: isMovable,
            isResizable: isResizable,
            isMinimized: isMinimized,
            isFullScreen: isFullScreen,
            isHidden: isHidden
        )
    }

    /// 只换最小化状态，其它读数保持不变。
    func withMinimized(_ minimized: Bool) -> LiveWindow {
        LiveWindow(
            facts: facts,
            frame: frame,
            title: title,
            subrole: subrole,
            isMovable: isMovable,
            isResizable: isResizable,
            isMinimized: minimized,
            isFullScreen: isFullScreen,
            isHidden: isHidden
        )
    }

    /// 只换"应用是否被隐藏"，其它读数保持不变。假桌面用它模拟 Cmd+H 之后的窗口。
    ///
    /// 这一项是**应用**的状态（`NSRunningApplication.isHidden`），由读数侧填进 `LiveWindow`；
    /// 夹具从同一条路径换掉它，被验的才是 `isWorthRestoring` 的判据而不是夹具的构造顺序。
    func withHidden(_ hidden: Bool) -> LiveWindow {
        LiveWindow(
            facts: facts,
            frame: frame,
            title: title,
            subrole: subrole,
            isMovable: isMovable,
            isResizable: isResizable,
            isMinimized: isMinimized,
            isFullScreen: isFullScreen,
            isHidden: hidden
        )
    }
}

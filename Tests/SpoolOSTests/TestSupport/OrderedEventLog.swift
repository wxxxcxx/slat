import Foundation
import SpoolOS
import SpoolCore

/// 假读数、假写入、假诊断共用的一条有序事件日志。
///
/// 布局的次序不变量（先盖后移、先读后写）只能从"谁在什么时候被要求做什么"里看出来，所以几个替身
/// 必须往同一条时间线上写，而不是各记一份。后续 ticket 的替身呈现与截图假实现只需给 `Event` 增加
/// case，不必另起一套日志。
final class OrderedEventLog: @unchecked Sendable {

    enum Event: Equatable {
        case read(ReadEvent)
        case write(WriteEvent)
        case spaceSwitch(SpaceSwitchEvent)
        case diagnostic(DiagnosticEvent)
        case standIn(StandInEvent)
        case capture(CaptureEvent)
    }

    /// 一次截图请求及其结果。
    ///
    /// 拍到了、被拒绝、窗口不存在是三种不同的结果，而引擎对它们的反应也不同（更新内容、降级成纯图标、
    /// 这一拍跳过）。所以这条事件记的是结果，而不只是"截过图"。
    struct CaptureEvent: Equatable {
        enum Outcome: Equatable {
            case ok
            case failed(CaptureFailure)
        }

        let windowID: WindowID
        let outcome: Outcome
    }

    /// 一次替身呈现或销毁。
    ///
    /// 次序不变量"替身必须先呈现并覆盖，真实窗口才可以被停到离屏"只能从"谁在什么时候被要求做
    /// 什么"里看出来，所以这条事件与写入事件共用一条时间线。
    struct StandInEvent: Equatable {
        enum Kind: Equatable {
            case present(StandInContent)
            case dismiss
        }

        let kind: Kind
        let windowID: WindowID
        let frame: Rect?
    }

    struct ReadEvent: Equatable {
        enum Kind: Equatable {
            case windows
            case window(WindowID)
            case windowIDs(Point)
            case limits(WindowID)
            case focusedWindow
            case displays
            case spaces(DisplayID)
            case currentSpace(DisplayID)
            case menuBarHeight(DisplayID)
            case activeSpace
            case spacesOfWindow(WindowID)
            case pointerLocation
        }

        let kind: Kind
    }

    struct SpaceSwitchEvent: Equatable {
        let target: SpaceID
        let display: DisplayID
        let outcome: SpaceSwitchOutcome
    }

    struct WriteEvent: Equatable {
        enum Kind: Equatable {
            case place
            case interactivePlace
            case park
            case raise
            case activate
            case minimize
        }

        let kind: Kind
        let windowID: WindowID
        let frame: Rect?
    }

    private let lock = NSLock()
    private var storage: [Event] = []

    var events: [Event] {
        lock.lock()
        defer { lock.unlock() }
        return storage
    }

    func record(_ event: Event) {
        lock.lock()
        defer { lock.unlock() }
        storage.append(event)
    }

    /// 读数请求，按发生顺序。这一列表不增长是"这一趟什么都没读"的直接证据。
    var reads: [ReadEvent] {
        events.compactMap {
            guard case .read(let read) = $0 else { return nil }
            return read
        }
    }

    /// 写入请求，按发生顺序。跳过条件成立时这条列表不应增长。
    var writes: [WriteEvent] {
        events.compactMap {
            guard case .write(let write) = $0 else { return nil }
            return write
        }
    }

    /// 诊断事件，按发生顺序。
    var diagnostics: [DiagnosticEvent] {
        events.compactMap {
            guard case .diagnostic(let event) = $0 else { return nil }
            return event
        }
    }

    /// 替身呈现与销毁，按发生顺序。
    var standIns: [StandInEvent] {
        events.compactMap {
            guard case .standIn(let event) = $0 else { return nil }
            return event
        }
    }

    /// 截图请求及其结果，按发生顺序。
    var captures: [CaptureEvent] {
        events.compactMap {
            guard case .capture(let event) = $0 else { return nil }
            return event
        }
    }

    /// Space 切换请求，按发生顺序。
    var spaceSwitches: [SpaceSwitchEvent] {
        events.compactMap {
            guard case .spaceSwitch(let event) = $0 else { return nil }
            return event
        }
    }
}

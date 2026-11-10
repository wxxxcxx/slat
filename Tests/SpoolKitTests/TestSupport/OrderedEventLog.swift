import Foundation
import SpoolKit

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
    }

    struct ReadEvent: Equatable {
        enum Kind: Equatable {
            case windows
            case window(WindowID)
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

    /// Space 切换请求，按发生顺序。
    var spaceSwitches: [SpaceSwitchEvent] {
        events.compactMap {
            guard case .spaceSwitch(let event) = $0 else { return nil }
            return event
        }
    }
}

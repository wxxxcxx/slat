import Foundation

/// Defines directional padding margins around a layout container or screen.
public struct LayoutPadding: Equatable, Hashable, Codable, Sendable, CustomStringConvertible {
    public var top: Double
    public var bottom: Double
    public var left: Double
    public var right: Double

    public init(
        top: Double = 12.0,
        bottom: Double = 12.0,
        left: Double = 12.0,
        right: Double = 12.0
    ) {
        self.top = top
        self.bottom = bottom
        self.left = left
        self.right = right
    }

    public init(all: Double) {
        self.top = all
        self.bottom = all
        self.left = all
        self.right = all
    }

    public init(horizontal: Double, vertical: Double) {
        self.top = vertical
        self.bottom = vertical
        self.left = horizontal
        self.right = horizontal
    }

    public static let `default` = LayoutPadding()
    public static let zero = LayoutPadding(top: 0, bottom: 0, left: 0, right: 0)

    private enum CodingKeys: String, CodingKey {
        case top
        case bottom
        case left
        case right
    }

    /// Decodes a *partial* padding block: an omitted side keeps its built-in 12pt value,
    /// so `{"padding": {"top": 4}}` is a valid config fragment instead of a decode error.
    public init(from decoder: Decoder) throws {
        let builtIn = LayoutPadding()
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.init(
            top: try container.decodeIfPresent(Double.self, forKey: .top) ?? builtIn.top,
            bottom: try container.decodeIfPresent(Double.self, forKey: .bottom) ?? builtIn.bottom,
            left: try container.decodeIfPresent(Double.self, forKey: .left) ?? builtIn.left,
            right: try container.decodeIfPresent(Double.self, forKey: .right) ?? builtIn.right
        )
    }

    public var horizontalTotal: Double {
        left + right
    }

    public var verticalTotal: Double {
        top + bottom
    }

    public var description: String {
        "LayoutPadding(top: \(top), bottom: \(bottom), left: \(left), right: \(right))"
    }
}

/// The offscreen corner where windows that do not fit into their containers are parked.
public enum OffscreenCorner: String, Equatable, Hashable, Codable, Sendable, CustomStringConvertible {
    case bottomLeft
    case bottomRight
    case left
    case right

    public var description: String {
        rawValue
    }
}

/// Focus wrapping mode determining behavior when a directional focus navigation reaches an edge.
/// Matches i3wm's `focus_wrapping` options (`include/data.h:168-173`, `src/config.c:229`).
public enum FocusWrapping: String, Equatable, Hashable, Codable, Sendable, CustomStringConvertible {
    case off
    case on
    case force
    case workspace

    public var description: String {
        rawValue
    }

    /// Parses string values matching i3's `focus_wrapping` config syntax:
    /// `yes` / `on` -> `.on`
    /// `no` / `off` -> `.off`
    /// `force` -> `.force`
    /// `workspace` -> `.workspace`
    public init?(i3String: String) {
        switch i3String.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "yes", "on", "true":
            self = .on
        case "no", "off", "false":
            self = .off
        case "force":
            self = .force
        case "workspace":
            self = .workspace
        default:
            return nil
        }
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        if let boolVal = try? container.decode(Bool.self) {
            self = boolVal ? .on : .off
            return
        }
        let str = try container.decode(String.self)
        if let mode = FocusWrapping(i3String: str) {
            self = mode
            return
        }
        throw DecodingError.dataCorruptedError(
            in: container,
            debugDescription: "Invalid FocusWrapping value: '\(str)'"
        )
    }
}

/// Global visual and geometric configuration for tiling layout and proxy rendering.
public struct LayoutConfig: Equatable, Hashable, Codable, Sendable, CustomStringConvertible {
    /// Screen outer margins inset from visible screen bounds.
    public var padding: LayoutPadding

    /// Spacing between adjacent tiled containers.
    public var gap: Double

    /// Spread distance for the focus backdrop bubble aura extending into the gap.
    public var backdropSpread: Double

    /// Offscreen corner used to park real windows when they drop below minimum size.
    public var offscreenCorner: OffscreenCorner

    /// Minimum container size threshold below which window snapshots are replaced with an icon-only proxy.
    public var iconOnlyThreshold: Size

    /// Refresh interval in milliseconds for background offscreen snapshot updates.
    public var snapshotRefreshIntervalMs: Int

    /// The absolute minimum physical container size allowed when resizing or dragging split handles.
    public var minContainerSize: Size

    /// Corner radius applied to managed windows and focus backdrop bubbles.
    public var windowCornerRadius: Double

    /// Focus wrapping policy when directional navigation hits a boundary.
    ///
    /// The default is `.off` (a boundary is a dead end), which deliberately diverges from
    /// i3's compiled-in default of `focus_wrapping yes` (`include/data.h:168-173`,
    /// `src/config.c:229`). i3 ships `on` mainly so that "focus parent" has a visible
    /// purpose: pressing a direction at the outermost edge jumps to the far end. That
    /// jump-back is surprising if you never use `focus parent`, so Spool defaults to the
    /// more intuitive `off`; `on` / `force` / `workspace` stay reachable through
    /// `~/.config/spool/config.json` (see `LayoutConfig.load(from:)`).
    public var focusWrapping: FocusWrapping

    public init(
        padding: LayoutPadding = LayoutPadding(),
        gap: Double = 12.0,
        backdropSpread: Double? = nil,
        offscreenCorner: OffscreenCorner = .bottomRight,
        iconOnlyThreshold: Size = Size(width: 200, height: 150),
        snapshotRefreshIntervalMs: Int = 500,
        minContainerSize: Size = Size(width: 80, height: 80),
        windowCornerRadius: Double = 10.0,
        focusWrapping: FocusWrapping = .off
    ) {
        self.padding = padding
        self.gap = gap
        self.backdropSpread = backdropSpread ?? (gap / 2.0)
        self.offscreenCorner = offscreenCorner
        self.iconOnlyThreshold = iconOnlyThreshold
        self.snapshotRefreshIntervalMs = snapshotRefreshIntervalMs
        self.minContainerSize = minContainerSize
        self.windowCornerRadius = windowCornerRadius
        self.focusWrapping = focusWrapping
    }

    public static let `default` = LayoutConfig()

    public var description: String {
        "LayoutConfig(padding: \(padding), gap: \(gap), spread: \(backdropSpread), corner: \(offscreenCorner), focusWrapping: \(focusWrapping))"
    }

    // MARK: - Decoding (partial config support)

    private enum CodingKeys: String, CodingKey {
        case padding
        case gap
        case backdropSpread
        case offscreenCorner
        case iconOnlyThreshold
        case snapshotRefreshIntervalMs
        case minContainerSize
        case windowCornerRadius
        case focusWrapping
    }

    /// Decodes a user config file that only needs to mention the keys it wants to change.
    ///
    /// Three deliberate behaviours:
    /// 1. **Partial**: every key is read with `decodeIfPresent` and falls back to the
    ///    built-in default, so `{"focusWrapping": "off"}` is a complete, valid file.
    /// 2. **Unknown keys ignored**: `CodingKeys` lists only the supported fields and the
    ///    decoder never asks for anything else, so `{"futureField": 1}` decodes fine.
    ///    This keeps old Spool binaries usable with newer config files.
    /// 3. **Illegal values rejected**: a present-but-wrong value throws instead of silently
    ///    degrading to the default. `FocusWrapping.init(from:)` throws `.dataCorrupted`
    ///    for an unknown spelling, and a type mismatch (e.g. `"gap": "wide"`) throws too.
    public init(from decoder: Decoder) throws {
        let builtIn = LayoutConfig()
        let container = try decoder.container(keyedBy: CodingKeys.self)
        let decodedGap = try container.decodeIfPresent(Double.self, forKey: .gap) ?? builtIn.gap
        self.init(
            padding: try container.decodeIfPresent(LayoutPadding.self, forKey: .padding) ?? builtIn.padding,
            gap: decodedGap,
            // `backdropSpread` is derived from `gap` when the file does not set it, which is
            // exactly what the memberwise initializer does with a `nil` argument.
            backdropSpread: try container.decodeIfPresent(Double.self, forKey: .backdropSpread),
            offscreenCorner: try container.decodeIfPresent(OffscreenCorner.self, forKey: .offscreenCorner) ?? builtIn.offscreenCorner,
            iconOnlyThreshold: try container.decodeIfPresent(Size.self, forKey: .iconOnlyThreshold) ?? builtIn.iconOnlyThreshold,
            snapshotRefreshIntervalMs: try container.decodeIfPresent(Int.self, forKey: .snapshotRefreshIntervalMs) ?? builtIn.snapshotRefreshIntervalMs,
            minContainerSize: try container.decodeIfPresent(Size.self, forKey: .minContainerSize) ?? builtIn.minContainerSize,
            windowCornerRadius: try container.decodeIfPresent(Double.self, forKey: .windowCornerRadius) ?? builtIn.windowCornerRadius,
            focusWrapping: try container.decodeIfPresent(FocusWrapping.self, forKey: .focusWrapping) ?? builtIn.focusWrapping
        )
    }
}

// MARK: - Config File Loading

extension LayoutConfig {
    /// Absolute path of the user config file: `~/.config/spool/config.json`.
    public static var defaultConfigPath: String {
        FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent(".config/spool/config.json")
            .path
    }

    /// Loads the user config file, falling back to `LayoutConfig.default` when it is unusable.
    ///
    /// Behaviour, in order:
    /// - File missing: return the default config silently. Never creates the file, never errors.
    /// - File unreadable / invalid UTF-8 / invalid JSON / invalid field value: write one line to
    ///   `stderr` naming the path and the reason, then return the default config. Starting the
    ///   window manager with no configuration beats refusing to start.
    /// - File valid: return the decoded config, with unmentioned fields at their defaults.
    ///
    /// This is read once at construction time; there is no hot reload, so editing the file
    /// requires restarting the daemon.
    public static func load(from path: String = LayoutConfig.defaultConfigPath) -> LayoutConfig {
        guard FileManager.default.fileExists(atPath: path) else {
            return .default
        }
        do {
            let data = try Data(contentsOf: URL(fileURLWithPath: path))
            return try JSONDecoder().decode(LayoutConfig.self, from: data)
        } catch {
            FileHandle.standardError.write(
                Data("spool: config error at \(path): \(error); using built-in defaults.\n".utf8)
            )
            return .default
        }
    }
}

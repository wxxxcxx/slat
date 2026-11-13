import Foundation
import SpoolSettings

/// The configuration file shipped inside the `SpoolLuaConfig` resource bundle.
///
/// The file lives at `Sources/SpoolLuaConfig/Resources/default.lua` — inside the target, not in
/// the repository root — and `Package.swift` copies exactly that one file into the bundle
/// (`resources: [.copy("Resources/default.lua")]`).
///
/// Shipping one named file instead of copying a whole directory is deliberate: a
/// directory-wide `.copy()` would also pack any editor backup, temporary file or private
/// key that happened to sit next to the default, and those would ship with the product.
/// Because the resource is a single file, its bundle path is the bare `default.lua`, with
/// no subdirectory component.
public enum BundledDefaultConfig {
    /// File base name of the shipped default configuration.
    public static let fileName = "default"

    /// File extension of the shipped default configuration.
    public static let fileExtension = "lua"

    /// Location of the shipped default configuration inside the resource bundle.
    ///
    /// `nil` when the resource is absent, which only happens if the target is built
    /// without its resources.
    public static var url: URL? {
        Bundle.module.url(forResource: fileName, withExtension: fileExtension)
    }

    /// Full text of the shipped default configuration, or `nil` when it cannot be read.
    public static func text() -> String? {
        guard let url else { return nil }
        return try? String(contentsOf: url, encoding: .utf8)
    }
}

extension LayoutConfig {
    /// Absolute path of the user configuration file: `~/.config/spool/init.lua`.
    public static var userConfigPath: String {
        FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent(".config/spool/init.lua")
            .path
    }

    /// Absolute path of the user configuration file, kept for source compatibility with
    /// the JSON era. Same value as `userConfigPath`.
    public static var defaultConfigPath: String { userConfigPath }

    /// 解析一段 Lua 配置，不触碰文件系统。
    ///
    /// 每个字段都可省略，省略时取内存内置默认。语法、运行时、求值预算或字段类型错误都会抛出；
    /// 加载入口随后整份回退到 bundled `default.lua`，不会保留已经读出的部分字段：半套配置比
    /// 明确回退更难诊断。
    ///
    /// `keys` 与其他字段一样在这里读取，所以任何一个坏绑定都会拒绝整个 chunk：无法解析的
    /// `chord`、未知 `action`、条目缺字段或条目不是表都会抛出。`keys = {}` 是合法的空列表；
    /// 缺省 `keys` 保持内置空列表。未知全局变量被忽略，以保持向前兼容。
    public static func parseLua(_ source: String, chunkName: String = "config.lua") throws -> LayoutConfig {
        let lua = LuaRuntime(sandboxMode: .config)
        try lua.evaluate(source, chunkName: chunkName)

        let builtIn = LayoutConfig()

        let padding = try readPadding(lua, builtIn: builtIn.padding)
        let gap = try readNumber(lua, global: "gap") ?? builtIn.gap
        let backdropSpread = try readNumber(lua, global: "backdropSpread")
        let offscreenCorner = try readOffscreenCorner(lua) ?? builtIn.offscreenCorner
        let iconOnlyThreshold = try readSize(lua, global: "iconOnlyThreshold") ?? builtIn.iconOnlyThreshold
        let snapshotRefreshIntervalMs = try readWholeNumber(lua, global: "snapshotRefreshIntervalMs")
            ?? builtIn.snapshotRefreshIntervalMs
        let minContainerSize = try readSize(lua, global: "minContainerSize") ?? builtIn.minContainerSize
        let windowCornerRadius = try readNumber(lua, global: "windowCornerRadius") ?? builtIn.windowCornerRadius
        let focusWrapping = try readFocusWrapping(lua) ?? builtIn.focusWrapping
        let keyBindings = try readKeyBindings(lua)

        return LayoutConfig(
            padding: padding,
            gap: gap,
            backdropSpread: backdropSpread,
            offscreenCorner: offscreenCorner,
            iconOnlyThreshold: iconOnlyThreshold,
            snapshotRefreshIntervalMs: snapshotRefreshIntervalMs,
            minContainerSize: minContainerSize,
            windowCornerRadius: windowCornerRadius,
            focusWrapping: focusWrapping,
            keyBindings: keyBindings
        )
    }

    /// Parses a chunk and returns only its key bindings.
    ///
    /// A thin convenience over `parseLua`, not a second parser: the bindings come from the
    /// same single evaluation, so this cannot disagree with what `parseLua` (and therefore
    /// `LayoutConfig.load(from:)`) produces for the same text. The event layer only needs the
    /// bindings, and a test that asserts on bindings alone should not have to spell out the
    /// eight layout fields.
    ///
    /// Like `parseLua`, a bad `keys` entry throws and the caller is expected to treat the
    /// whole configuration as unusable.
    public static func parseKeyBindings(
        _ source: String,
        chunkName: String = "config.lua"
    ) throws -> [KeyBinding] {
        try parseLua(source, chunkName: chunkName).keyBindings
    }

    /// 加载内存中的配置文本；用户文本不可用时回退 bundled default，并向 `stderr` 写一行原因。
    ///
    /// 这是已有源码文本的调用方入口，例如对刚读出的文件做求值的 `spool config check`，或向测试
    /// 喂入字面量 chunk；它避免每个调用点重复 `try` / `catch` / `stderr`。
    /// 本方法不抛错。用户文本不可用时返回解析后的 bundled `default.lua`；只有该资源缺失或也无法
    /// 解析时才返回内存 `LayoutConfig.default`。两层级保留 bundled 作为唯一键位真值源，同时保证
    /// 资源损坏时 daemon 仍能启动。
    ///
    /// - Parameters:
    ///   - source: 用户配置文本。
    ///   - chunkName: Lua 诊断中显示的 chunk 名。
    ///   - bundledSource: 可注入的 bundled 文本，测试用它脱离安装资源；生产默认读取编译进 target
    ///     的资源。
    ///
    /// 不要与 `load(from:)` 混淆：后者接收文件路径，在文件缺失时从 bundled default 创建，并提示
    /// 遗留的 `config.json`。
    public static func load(
        fromSource source: String,
        chunkName: String = "config.lua",
        bundledSource: () -> String? = BundledDefaultConfig.text
    ) -> LayoutConfig {
        do {
            return try parseLua(source, chunkName: chunkName)
        } catch let error as LuaRuntimeError {
            reportSourceFailure(chunkName: chunkName, reason: error.message)
            return loadBundledDefault(from: bundledSource)
        } catch {
            reportSourceFailure(chunkName: chunkName, reason: "\(error)")
            return loadBundledDefault(from: bundledSource)
        }
    }

    /// 用户配置被拒绝后解析随包默认配置。
    ///
    /// bundled 文件是回退链的第二层；若它缺失或无法解析，才使用不会抛错的内存
    /// `LayoutConfig.default` 作为最终 fail-safe。
    private static func loadBundledDefault(
        from bundledSource: () -> String?
    ) -> LayoutConfig {
        guard let source = bundledSource() else {
            reportBundledDefaultFailure(reason: "the bundled default configuration is missing")
            return .default
        }

        do {
            return try parseLua(source, chunkName: "default.lua")
        } catch let error as LuaRuntimeError {
            reportBundledDefaultFailure(reason: error.message)
            return .default
        } catch {
            reportBundledDefaultFailure(reason: "\(error)")
            return .default
        }
    }

    /// 加载用户配置；文件缺失时从 bundled default 创建。
    ///
    /// 行为顺序：
    /// - 目标文件旁存在 `~/.config/spool/config.json`：向 `stderr` 打印一行，说明该文件不再读取；
    ///   不删除也不重命名它。
    /// - 目标文件缺失：创建目录，把 bundled `default.lua` 复制过去，并加载刚写入的文件。写入失败时
    ///   改用已解析的 bundled default，而不是崩溃。
    /// - 目标文件存在：永不修改。不可读、语法错误、运行时错误、
    ///   超时或字段类型错误时各向 `stderr` 打一行，并整份返回解析后的 bundled default。若 bundled
    ///   资源也缺失或非法，最终才返回内存 `LayoutConfig.default`。
    ///
    /// 此方法只在 daemon 启动时运行一次，没有热重载，所以修改文件后需重启才生效。
    ///
    /// 这里刻意不委托 `load(fromSource:)`：文件版负责启动复制，并在 `stderr` 中报告真实路径；内存版
    /// 只能报告 chunk 名。共用一条路径会丢掉用户定位坏文件所需的路径文本。
    public static func load(
        from path: String = LayoutConfig.defaultConfigPath,
        bundledSource: () -> String? = BundledDefaultConfig.text
    ) -> LayoutConfig {
        warnIfLegacyJSONExists(beside: path)

        let fileManager = FileManager.default
        if !fileManager.fileExists(atPath: path) {
            guard writeBundledDefaultConfig(to: path, bundledSource: bundledSource) else {
                return loadBundledDefault(from: bundledSource)
            }
        }

        let source: String
        do {
            source = try String(contentsOfFile: path, encoding: .utf8)
        } catch {
            reportConfigFailure(path: path, reason: "\(error)")
            return loadBundledDefault(from: bundledSource)
        }

        do {
            return try parseLua(source, chunkName: "config.lua")
        } catch let error as LuaRuntimeError {
            reportConfigFailure(path: path, reason: error.message)
            return loadBundledDefault(from: bundledSource)
        } catch {
            reportConfigFailure(path: path, reason: "\(error)")
            return loadBundledDefault(from: bundledSource)
        }
    }

    // MARK: - Startup copy

    /// 把 bundled default 写入 `path`，必要时创建父目录。
    ///
    /// bundled 文本不可用或写入失败（权限、磁盘满）时返回 `false`。写入失败在这里打印一行；
    /// bundled 文本缺失则由 `loadBundledDefault(from:)` 报告，并继续执行回退链。
    private static func writeBundledDefaultConfig(
        to path: String,
        bundledSource: () -> String?
    ) -> Bool {
        guard let defaultText = bundledSource() else { return false }

        let url = URL(fileURLWithPath: path)
        do {
            try FileManager.default.createDirectory(
                at: url.deletingLastPathComponent(),
                withIntermediateDirectories: true
            )
            try defaultText.write(to: url, atomically: true, encoding: .utf8)
            return true
        } catch {
            reportConfigFailure(
                path: path,
                reason: "cannot write the default configuration: \(error)"
            )
            return false
        }
    }

    /// Prints the one-line notice for a leftover `config.json` sibling of the Lua config.
    ///
    /// The notice exists so a user whose JSON config silently stopped applying learns why.
    /// The JSON file is left on disk untouched; migrating it is a separate change.
    private static func warnIfLegacyJSONExists(beside path: String) {
        let legacy = URL(fileURLWithPath: path)
            .deletingLastPathComponent()
            .appendingPathComponent("config.json")
            .path
        guard FileManager.default.fileExists(atPath: legacy) else { return }
        FileHandle.standardError.write(
            Data("spool: found \(legacy) but it is no longer read; the config is now \(path)\n".utf8)
        )
    }

    /// Writes one diagnostic line to `stderr` for a file that could not be used.
    private static func reportConfigFailure(path: String, reason: String) {
        FileHandle.standardError.write(
            Data("spool: config error at \(path): \(reason); using bundled defaults.\n".utf8)
        )
    }

    /// Writes one diagnostic line to `stderr` for a chunk that has no file behind it.
    ///
    /// The same `spool: config error …` shape as `reportConfigFailure(path:reason:)`, with the
    /// chunk name where the path would be, so the two kinds of failure read alike in a log.
    private static func reportSourceFailure(chunkName: String, reason: String) {
        FileHandle.standardError.write(
            Data("spool: config error in \(chunkName): \(reason); using bundled defaults.\n".utf8)
        )
    }

    /// 报告回退链第二层也不可用。
    private static func reportBundledDefaultFailure(reason: String) {
        FileHandle.standardError.write(
            Data("spool: bundled default error: \(reason); using built-in defaults.\n".utf8)
        )
    }

    // MARK: - Field readers

    /// Reads the `padding` table, keeping the built-in side values for omitted sides.
    ///
    /// `padding = { top = 4 }` is valid and keeps 12 for the other three sides, exactly as
    /// the JSON decoder did. `padding = 4` is a type error.
    private static func readPadding(_ lua: LuaRuntime, builtIn: LayoutPadding) throws -> LayoutPadding {
        switch lua.kind(ofGlobal: "padding") {
        case .absent:
            return builtIn
        case .table:
            return LayoutPadding(
                top: try readTableNumber(lua, "top", in: "padding") ?? builtIn.top,
                bottom: try readTableNumber(lua, "bottom", in: "padding") ?? builtIn.bottom,
                left: try readTableNumber(lua, "left", in: "padding") ?? builtIn.left,
                right: try readTableNumber(lua, "right", in: "padding") ?? builtIn.right
            )
        case let other:
            throw typeMismatch(name: "padding", expected: "table", found: other)
        }
    }

    /// Reads a `Size` from a global `{ width = …, height = … }` table.
    private static func readSize(_ lua: LuaRuntime, global: String) throws -> Size? {
        switch lua.kind(ofGlobal: global) {
        case .absent:
            return nil
        case .table:
            guard let width = try readTableNumber(lua, "width", in: global) else {
                throw missingField(global: global, field: "width")
            }
            guard let height = try readTableNumber(lua, "height", in: global) else {
                throw missingField(global: global, field: "height")
            }
            return Size(width: width, height: height)
        case let other:
            throw typeMismatch(name: global, expected: "table", found: other)
        }
    }

    /// Reads a numeric global, throwing when the global exists with another type.
    private static func readNumber(_ lua: LuaRuntime, global: String) throws -> Double? {
        do {
            return try lua.optionalNumber(global)
        } catch let error as LuaRuntimeError {
            throw LuaRuntimeError(message: prefixed(error.message))
        }
    }

    /// Reads a numeric global that must not have a fractional part (`Int` fields).
    private static func readWholeNumber(_ lua: LuaRuntime, global: String) throws -> Int? {
        guard let value = try readNumber(lua, global: global) else { return nil }
        guard value.rounded() == value, value.magnitude < Double(Int.max) else {
            throw LuaRuntimeError(
                message: prefixed("\(global) is \(value), expected a whole number")
            )
        }
        return Int(value)
    }

    /// Reads a numeric field of a global table, throwing when the field has another type.
    private static func readTableNumber(_ lua: LuaRuntime, _ field: String, in table: String) throws -> Double? {
        do {
            return try lua.checkedNumberField(field, in: table)
        } catch let error as LuaRuntimeError {
            throw LuaRuntimeError(message: prefixed(error.message))
        }
    }

    /// Reads `focusWrapping`, accepting both the i3 spellings and a plain boolean.
    private static func readFocusWrapping(_ lua: LuaRuntime) throws -> FocusWrapping? {
        switch lua.kind(ofGlobal: "focusWrapping") {
        case .absent:
            return nil
        case .string:
            let raw = try readString(lua, global: "focusWrapping") ?? ""
            guard let mode = FocusWrapping(i3String: raw) else {
                throw LuaRuntimeError(
                    message: prefixed("focusWrapping is \"\(raw)\", expected off, on, force or workspace")
                )
            }
            return mode
        case .boolean:
            return try readBoolean(lua, global: "focusWrapping") == true ? .on : .off
        case let other:
            throw typeMismatch(name: "focusWrapping", expected: "string", found: other)
        }
    }

    /// Reads `offscreenCorner`, which must be one of the four `OffscreenCorner` spellings.
    private static func readOffscreenCorner(_ lua: LuaRuntime) throws -> OffscreenCorner? {
        switch lua.kind(ofGlobal: "offscreenCorner") {
        case .absent:
            return nil
        case .string:
            let raw = try readString(lua, global: "offscreenCorner") ?? ""
            guard let corner = OffscreenCorner(rawValue: raw) else {
                throw LuaRuntimeError(
                    message: prefixed(
                        "offscreenCorner is \"\(raw)\", expected bottomLeft, bottomRight, left or right"
                    )
                )
            }
            return corner
        case let other:
            throw typeMismatch(name: "offscreenCorner", expected: "string", found: other)
        }
    }

    private static func readString(_ lua: LuaRuntime, global: String) throws -> String? {
        do {
            return try lua.optionalString(global)
        } catch let error as LuaRuntimeError {
            throw LuaRuntimeError(message: prefixed(error.message))
        }
    }

    private static func readBoolean(_ lua: LuaRuntime, global: String) throws -> Bool? {
        do {
            return try lua.optionalBoolean(global)
        } catch let error as LuaRuntimeError {
            throw LuaRuntimeError(message: prefixed(error.message))
        }
    }


    /// Reads the `keys` table into an ordered list of bindings.
    ///
    /// The rules, all of which reject the **whole** chunk rather than one entry:
    /// - absent `keys` → empty list (no global hotkeys), not an error
    /// - `keys = {}` → empty list, not an error
    /// - `keys` present but not a table → type error
    /// - a map-shaped table (`keys = { reconcile = "cmd+alt+r" }`) → error, because it would
    ///   otherwise read as zero entries and look like "no hotkeys configured"
    /// - an entry that is not a table → error
    /// - `chord` or `action` missing → error
    /// - `chord` or `action` present with a non-string type → error
    /// - a chord string that does not parse → error naming the offending text
    /// - an `action` string that is not one of `HotkeyAction.allCases` → error listing the
    ///   accepted names
    /// - the same chord twice → error naming both positions
    ///
    /// A duplicate is an error rather than "first wins" or "last wins" because there is no
    /// reading of `keys` in which both entries can hold: silently dropping one means the user's
    /// second action never fires and nothing says so. That is exactly the failure mode the
    /// whole-file fallback rule exists to prevent, and it is consistent with the other fields,
    /// where a present-but-illegal value also rejects the file instead of degrading quietly.
    private static func readKeyBindings(_ lua: LuaRuntime) throws -> [KeyBinding] {
        switch lua.kind(ofGlobal: "keys") {
        case .absent:
            return []
        case .table:
            break
        case let other:
            throw typeMismatch(name: "keys", expected: "table", found: other)
        }

        let count = lua.tableLength("keys")
        guard count > 0 else {
            guard !lua.tableHasAnyKey(named: "keys") else {
                throw LuaRuntimeError(
                    message: prefixed(
                        "keys is a table but not a list, expected { { chord = …, action = … }, … }"
                    )
                )
            }
            return []
        }

        var bindings: [KeyBinding] = []
        bindings.reserveCapacity(count)
        var positionsByChord: [KeyChord: Int] = [:]

        for index in 1...count {
            let entryKind = lua.tableEntryKind(ofTable: "keys", index: index)
            guard entryKind == .table else {
                throw LuaRuntimeError(
                    message: prefixed(
                        "keys[\(index)] is \(entryKind), expected a table with chord and action fields"
                    )
                )
            }

            let chordText = try readKeyField(lua, index: index, field: "chord")
            let actionText = try readKeyField(lua, index: index, field: "action")

            let chord: KeyChord
            do {
                chord = try KeyChord(parsing: chordText)
            } catch let error as KeyChordError {
                throw LuaRuntimeError(
                    message: prefixed("keys[\(index)].chord is \"\(chordText)\": \(error)")
                )
            }

            guard let action = HotkeyAction(rawValue: actionText) else {
                let accepted = HotkeyAction.allCases.map(\.rawValue).joined(separator: ", ")
                throw LuaRuntimeError(
                    message: prefixed(
                        "keys[\(index)].action is \"\(actionText)\", expected one of \(accepted)"
                    )
                )
            }

            if let earlier = positionsByChord[chord] {
                throw LuaRuntimeError(
                    message: prefixed(
                        "keys[\(index)].chord \"\(chord)\" is already bound at keys[\(earlier)]; each chord can appear once"
                    )
                )
            }
            positionsByChord[chord] = index
            bindings.append(KeyBinding(chord: chord, action: action))
        }

        return bindings
    }

    /// Reads one string field of `keys[index]`, rejecting a missing or wrongly typed field.
    private static func readKeyField(_ lua: LuaRuntime, index: Int, field: String) throws -> String {
        do {
            guard let value = try lua.checkedStringField(field, in: "keys", index: index) else {
                throw LuaRuntimeError(message: "keys[\(index)].\(field) is missing, expected a string")
            }
            return value
        } catch let error as LuaRuntimeError {
            throw LuaRuntimeError(message: prefixed(error.message))
        }
    }
    // MARK: - Error text

    /// Prefix for messages this loader invents itself. Genuine Lua errors already start with
    /// `config.lua:<line>:`, so only the loader-made ones need it.
    private static let chunkPrefix = "config.lua: "

    private static func prefixed(_ message: String) -> String {
        message.hasPrefix(chunkPrefix) ? message : chunkPrefix + message
    }

    private static func typeMismatch(name: String, expected: String, found: LuaValueKind) -> LuaRuntimeError {
        LuaRuntimeError(message: prefixed("\(name) is \(found), expected \(expected)"))
    }

    private static func missingField(global: String, field: String) -> LuaRuntimeError {
        LuaRuntimeError(message: prefixed("\(global).\(field) is missing, expected a number"))
    }
}

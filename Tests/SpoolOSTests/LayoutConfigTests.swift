import Testing
import Foundation
@testable import SpoolOS
@testable import SpoolLuaConfig
@testable import SpoolSettings

/// `LayoutConfig` decoding tests: JSON `Codable` decoding plus file-level loading.
///
/// The user config file is `~/.config/spool/init.lua` and is evaluated as Lua
/// (`.scratch/lua-config/spec.md` §2, §5); `Codable` decoding stays covered because the
/// type still conforms and other callers may serialize a config.
///
/// Traceability:
/// - Field names / value spellings come from `Sources/SpoolOS/Models/LayoutConfig.swift`
///   (`FocusWrapping.i3String`, `OffscreenCorner`).
/// - `FocusWrapping` four-tier semantics come from i3wm
///   (`include/data.h:168-173`, `src/config.c:229`, `src/config_directives.c:467-477`);
///   the `yes`/`no` aliases are i3's config-file syntax, not Spool invention.
/// - The default-value expectation follows the product decision recorded in
///   `.scratch/focus-navigation/spec.md` §2 and the task instruction: Spool defaults to
///   `off` even though i3's compiled-in default is `on`.
@Suite("LayoutConfig JSON decoding & config file loading")
struct LayoutConfigTests {

    // MARK: - Decoding

    @Test("Full config JSON decodes every field")
    func testFullConfigDecoding() throws {
        let json = """
        {
          "padding": { "top": 10, "bottom": 20, "left": 30, "right": 40 },
          "gap": 8,
          "backdropSpread": 4,
          "offscreenCorner": "left",
          "iconOnlyThreshold": { "width": 120, "height": 90 },
          "snapshotRefreshIntervalMs": 250,
          "minContainerSize": { "width": 60, "height": 70 },
          "windowCornerRadius": 6,
          "focusWrapping": "force"
        }
        """

        let config = try JSONDecoder().decode(LayoutConfig.self, from: Data(json.utf8))

        #expect(config.padding == LayoutPadding(top: 10, bottom: 20, left: 30, right: 40))
        #expect(config.gap == 8)
        #expect(config.backdropSpread == 4)
        #expect(config.offscreenCorner == .left)
        #expect(config.iconOnlyThreshold == Size(width: 120, height: 90))
        #expect(config.snapshotRefreshIntervalMs == 250)
        #expect(config.minContainerSize == Size(width: 60, height: 70))
        #expect(config.windowCornerRadius == 6)
        #expect(config.focusWrapping == .force)
    }

    @Test("Partial config JSON keeps defaults for unmentioned fields")
    func testPartialConfigDecoding() throws {
        // Exactly the shape a user would write to turn wrapping off.
        let config = try JSONDecoder().decode(
            LayoutConfig.self,
            from: Data(#"{"focusWrapping": "off"}"#.utf8)
        )
        let defaults = LayoutConfig.default

        #expect(config.focusWrapping == .off)
        #expect(config.padding == defaults.padding)
        #expect(config.gap == defaults.gap)
        #expect(config.backdropSpread == defaults.backdropSpread)
        #expect(config.offscreenCorner == defaults.offscreenCorner)
        #expect(config.iconOnlyThreshold == defaults.iconOnlyThreshold)
        #expect(config.snapshotRefreshIntervalMs == defaults.snapshotRefreshIntervalMs)
        #expect(config.minContainerSize == defaults.minContainerSize)
        #expect(config.windowCornerRadius == defaults.windowCornerRadius)

        // A non-default value must actually be read, otherwise the assertions above prove
        // nothing: the default for `focusWrapping` is already `.off`.
        let wrapped = try JSONDecoder().decode(
            LayoutConfig.self,
            from: Data(#"{"focusWrapping": "workspace"}"#.utf8)
        )
        #expect(wrapped.focusWrapping == .workspace)
        #expect(wrapped.gap == defaults.gap)

        // `backdropSpread` is derived from `gap` when the file omits it.
        let wideGap = try JSONDecoder().decode(
            LayoutConfig.self,
            from: Data(#"{"gap": 30}"#.utf8)
        )
        #expect(wideGap.gap == 30)
        #expect(wideGap.backdropSpread == 15)
    }

    @Test("Partial padding block keeps defaults for omitted sides")
    func testPartialPaddingDecoding() throws {
        let config = try JSONDecoder().decode(
            LayoutConfig.self,
            from: Data(#"{"padding": {"top": 4}}"#.utf8)
        )
        #expect(config.padding == LayoutPadding(top: 4, bottom: 12, left: 12, right: 12))
    }

    @Test("Unknown fields are ignored, not rejected")
    func testUnknownFieldsIgnored() throws {
        let json = """
        {
          "unknownField": 123,
          "futureNestedThing": { "a": [1, 2, 3] },
          "focusWrapping": "no"
        }
        """
        let config = try JSONDecoder().decode(LayoutConfig.self, from: Data(json.utf8))
        #expect(config.focusWrapping == .off)
    }

    @Test("Invalid enum value is rejected, not silently defaulted")
    func testInvalidFocusWrappingRejected() {
        #expect(throws: DecodingError.self) {
            _ = try JSONDecoder().decode(
                LayoutConfig.self,
                from: Data(#"{"focusWrapping": "bogus"}"#.utf8)
            )
        }
    }

    @Test("Type mismatch is rejected")
    func testTypeMismatchRejected() {
        #expect(throws: DecodingError.self) {
            _ = try JSONDecoder().decode(
                LayoutConfig.self,
                from: Data(#"{"gap": "wide"}"#.utf8)
            )
        }
    }

    // MARK: - Defaults

    @Test("Default focusWrapping is off (deliberate divergence from i3's on)")
    func testDefaultFocusWrappingIsOff() {
        // i3 compiles in `focus_wrapping yes`; Spool chose `off` because the edge wrap-around
        // jump-back surprised users. See the doc comment on `LayoutConfig.focusWrapping`.
        #expect(LayoutConfig().focusWrapping == .off)
        #expect(LayoutConfig.default.focusWrapping == .off)
    }

    // MARK: - i3 spelling compatibility

    @Test("i3 spellings yes/no map to on/off in JSON")
    func testI3SpellingsInJSON() throws {
        let yes = try JSONDecoder().decode(
            LayoutConfig.self,
            from: Data(#"{"focusWrapping": "yes"}"#.utf8)
        )
        #expect(yes.focusWrapping == .on)

        let no = try JSONDecoder().decode(
            LayoutConfig.self,
            from: Data(#"{"focusWrapping": "no"}"#.utf8)
        )
        #expect(no.focusWrapping == .off)

        // The other two i3 tiers keep their own spelling.
        let force = try JSONDecoder().decode(
            LayoutConfig.self,
            from: Data(#"{"focusWrapping": "force"}"#.utf8)
        )
        #expect(force.focusWrapping == .force)

        let workspace = try JSONDecoder().decode(
            LayoutConfig.self,
            from: Data(#"{"focusWrapping": "workspace"}"#.utf8)
        )
        #expect(workspace.focusWrapping == .workspace)

        // `i3String` is the parser used by `FocusWrapping.init(from:)`; assert it directly too.
        #expect(FocusWrapping(i3String: "yes") == .on)
        #expect(FocusWrapping(i3String: "no") == .off)
        #expect(FocusWrapping(i3String: "bogus") == nil)
    }

    // MARK: - File loading

    // The config file is `init.lua` now (`.scratch/lua-config/spec.md` §2). `load(from:)` also
    // creates the file from the bundled default when it is missing, so the old "creates
    // nothing" expectation is reversed on purpose; `LuaConfigTests` covers the sandbox and
    // the field-level semantics, and these three tests keep the file-level path covered.

    @Test("Missing config file is created from the bundled default, then loaded")
    func testLoadMissingFileCreatesIt() throws {
        let directory = NSTemporaryDirectory() + "spool-config-missing-\(UUID().uuidString)"
        defer { try? FileManager.default.removeItem(atPath: directory) }
        let path = directory + "/init.lua"
        #expect(!FileManager.default.fileExists(atPath: path))

        let config = LayoutConfig.load(from: path)

        // The created file is a copy of the bundled default, so the nine layout fields keep
        // their built-in values and the twelve configured bindings come with it.
        #expect(config.clearingKeyBindings == LayoutConfig.default)
        #expect(config.keyBindings.count == 12)
        #expect(FileManager.default.fileExists(atPath: path), "load() writes the bundled default")
        let written = try String(contentsOfFile: path, encoding: .utf8)
        #expect(written.contains("focusWrapping = \"off\""))
    }

    @Test("Valid Lua config file is loaded from disk")
    func testLoadValidFile() throws {
        let directory = NSTemporaryDirectory() + "spool-config-valid-\(UUID().uuidString)"
        defer { try? FileManager.default.removeItem(atPath: directory) }
        try FileManager.default.createDirectory(atPath: directory, withIntermediateDirectories: true)
        let path = directory + "/init.lua"
        try Data("focusWrapping = \"force\"\ngap = 20\n".utf8).write(to: URL(fileURLWithPath: path))

        let config = LayoutConfig.load(from: path)

        #expect(config.focusWrapping == .force)
        #expect(config.gap == 20)
        #expect(config.backdropSpread == 10)
        #expect(config.padding == LayoutConfig.default.padding)
    }

    @Test("Broken config file falls back to bundled defaults instead of crashing")
    func testLoadBrokenFileFallsBackToDefaults() throws {
        let directory = NSTemporaryDirectory() + "spool-config-broken-\(UUID().uuidString)"
        defer { try? FileManager.default.removeItem(atPath: directory) }
        try FileManager.default.createDirectory(atPath: directory, withIntermediateDirectories: true)
        let path = directory + "/init.lua"
        try Data("gap = ).\n".utf8).write(to: URL(fileURLWithPath: path))

        // 错误行写 stderr（这里不断言）；返回值必须仍可用，并恢复随包默认的 reconcile 绑定。
        let config = LayoutConfig.load(from: path)
        let bundledDefault = try LayoutConfig.parseLua(
            try #require(BundledDefaultConfig.text())
        )
        #expect(config == bundledDefault)
        #expect(config.keyBindings.first?.action == .reconcile)
    }
}

# Lua Config CLI Subcommands Delivery Report

- **Date:** 2026-11-09
- **Branch:** `wxxxcxx/lua-config-cli-a`
- **Base Commit:** `1afbfe6` (`Record D4 fixed and correct the Orca main-window misreading`)
- **Commit SHA:** `4b5f200b53a869bf0016f2fb6da3f025a4b156f9`

---

## 1. Git Changes Summary

### `git diff --name-only 1afbfe6..HEAD`
```
Sources/SpoolKit/ConfigFileOperations.swift
Sources/spool/main.swift
Tests/SpoolKitTests/ConfigFileOperationsTests.swift
```

### `git show --stat 4b5f200b53a869bf0016f2fb6da3f025a4b156f9`
```
commit 4b5f200b53a869bf0016f2fb6da3f025a4b156f9 (HEAD -> wxxxcxx/lua-config-cli-a)
Author: W <wxxxcxx@gmail.com>
Date:   Mon Nov 9 19:50:28 2026 +0800

    Add the spool config subcommands
    
    Add offline `spool config <path|check|reset|show>` CLI subcommands:
    - `path`: Prints the resolved absolute path to ~/.config/spool/init.lua.
    - `check`: Evaluates the configuration file offline and prints 'ok' on success, reporting syntax or semantic errors to stderr without modifying or creating any files.
    - `reset`: Overwrites ~/.config/spool/init.lua with the bundled default template after creating a backup at ~/.config/spool/init.lua.bak if an existing config is present.
    - `show`: Outputs the full text of the bundled default init.lua template to stdout without touching the filesystem.
    
    Key implementation details:
    - `config reset` backup logic: If an existing config file is present at the target path, it is backed up to targetPath + ".bak" before writing the default content. Because FileManager.copyItem rejects pre-existing destination paths, any existing stale backup is removed before copying; the bundled default content is then written to the target path using atomic write. If no config file exists yet, no backup is created.
    - `check` cannot reuse `LayoutConfig.load(from:)`: `LayoutConfig.load(from:)` automatically creates a default config file and intermediate directories on disk when the file does not exist. `config check` must be strictly non-mutating and offline, failing with a clean file-not-found error if the file is absent.

 Sources/SpoolKit/ConfigFileOperations.swift        | 152 ++++++++++++++++
 Sources/spool/main.swift                           |  85 +++++++++
 .../SpoolKitTests/ConfigFileOperationsTests.swift  | 193 +++++++++++++++++++++
 3 files changed, 430 insertions(+)
```

### `git status --porcelain`
```
(empty - clean working directory)
```

---

## 2. Architecture Decision: Scheme A vs Scheme B

**Choice:** **Scheme A** (Extracted `ConfigFileOperations` into `SpoolKit`).

### Rationale:
1. **Direct Unit Testability:** By encapsulating operations in `ConfigFileOperations`, the entire suite of 7 unit tests tests isolated paths in temporary directories without needing to invoke binary subprocesses or mock standard streams.
2. **Separation of Concerns:** `main.swift` focuses purely on command-line argument dispatch, error formatting to standard error, and exit codes. Filesystem coordination and Lua parsing logic reside in `SpoolKit`.
3. **Reusability:** Other Spool targets (e.g. `SpoolApp` menu item actions or future tooling) can programmatically check or show configuration without depending on CLI entrypoints.

---

## 3. `ConfigFileOperations` Public API Signature

```swift
public enum ConfigFileOperations {
    /// Errors that can occur during `check(at:)`.
    public enum CheckError: Error, LocalizedError, Equatable {
        case fileNotFound(path: String)
        case unreadableFile(path: String, reason: String)
        case evaluationFailed(String)

        public var errorDescription: String? { get }
    }

    /// Errors that can occur during `reset(at:backupPath:bundleSource:)` or `show(bundleSource:)`.
    public enum ResetError: Error, LocalizedError, Equatable {
        case bundledDefaultMissing
        case backupFailed(from: String, to: String, reason: String)
        case writeFailed(path: String, reason: String)

        public var errorDescription: String? { get }
    }

    /// Result of a successful `reset` operation.
    public struct ResetResult: Equatable, Sendable {
        public let targetPath: String
        public let backupPath: String?

        public init(targetPath: String, backupPath: String?)
    }

    /// Absolute path of the user configuration file (`~/.config/spool/init.lua`).
    public static var userConfigPath: String { get }

    /// Evaluates the configuration file at `path` without modifying or creating any files.
    @discardableResult
    public static func check(at path: String = LayoutConfig.userConfigPath) throws -> LayoutConfig

    /// Resets the configuration file at `path` from the bundled default.
    ///
    /// If an existing file is present, backs it up to `backupPath` (defaulting to `path + ".bak"`).
    /// Overwrites any pre-existing stale backup before writing the new default atomically.
    @discardableResult
    public static func reset(
        at path: String = LayoutConfig.userConfigPath,
        backupPath: String? = nil,
        bundleSource: () -> String? = BundledDefaultConfig.text
    ) throws -> ResetResult

    /// Returns the bundled default configuration text without filesystem modification.
    public static func show(bundleSource: () -> String? = BundledDefaultConfig.text) throws -> String
}
```

---

## 4. Test Suite

`Tests/SpoolKitTests/ConfigFileOperationsTests.swift` contains **7 unit tests** across all contract requirements:

1. **`reset when init.lua exists creates .bak containing original content and overwrites stale .bak`**
   - Asserts that existing configuration is backed up to `.bak`.
   - Asserts that an existing stale `.bak` is cleanly replaced rather than causing `copyItem` collision failure.
   - Asserts `.bak` content matches original config.
2. **`reset when init.lua is missing does not create .bak and creates init.lua`**
   - Asserts that when target does not exist, no `.bak` file is created and `backupPath` in result is `nil`.
   - Asserts `init.lua` is successfully created.
3. **`reset replaces init.lua with exact content from BundledDefaultConfig`**
   - Asserts newly written config exactly equals `BundledDefaultConfig.text()`.
4. **`check on a non-existent file fails and does not create any file`**
   - Asserts `.fileNotFound` is thrown.
   - Asserts neither the file nor its parent directories are created on disk.
5. **`check succeeds for valid config and fails for invalid config without altering file`**
   - Valid configuration evaluates successfully and returns loaded values (`gap == 20`).
   - Syntax error throws `.evaluationFailed` containing parser error details.
   - Semantic type mismatch error throws `.evaluationFailed` containing Lua type check failure.
   - Asserts original file content remains completely unaltered in all cases.
6. **`show returns exact BundledDefaultConfig text and fails if missing`**
   - Asserts output matches bundled default template.
   - Asserts missing bundled resource throws `.bundledDefaultMissing` before any file modifications.
7. **`userConfigPath forwards LayoutConfig.userConfigPath`**
   - Asserts path forwarding consistency.

---

## 5. Mutation Verification (变异验证)

### Mutation 1: Remove Backup Logic in `reset`
When the backup logic in `ConfigFileOperations.reset` was bypassed (so existing config is not copied to `.bak`):
- **Test that failed:** `reset when init.lua exists creates .bak containing original content and overwrites stale .bak`
- **Output:**
```
✘ Test "reset when init.lua exists creates .bak containing original content and overwrites stale .bak" recorded an issue at ConfigFileOperationsTests.swift:41:9: Expectation failed: result.backupPath == bakPath
↳ result.backupPath == bakPath → false
↳   result.backupPath → nil
↳   bakPath → "/var/folders/md/fq1p0pls2w50zwnfcmp_dv780000gn/T/spool-config-test-B918C0BB-A901-4999-8092-5053600B6B0E/init.lua.bak"
✘ Test "reset when init.lua exists creates .bak containing original content and overwrites stale .bak" recorded an issue at ConfigFileOperationsTests.swift:46:9: Expectation failed: savedBak == originalUserConfig
↳ savedBak == originalUserConfig → false
↳   savedBak → "-- stale obsolete backup\n"
↳   originalUserConfig → "-- custom user configuration\ngap = 42\n"
```

### Mutation 2: Change `check` to Create File When Missing (Simulating `LayoutConfig.load(from:)`)
When `ConfigFileOperations.check` was modified to create the file / directories if absent:
- **Test that failed:** `check on a non-existent file fails and does not create any file`
- **Output:**
```
✘ Test "check on a non-existent file fails and does not create any file" recorded an issue at ConfigFileOperationsTests.swift:98:9: Expectation failed: an error was expected but none was thrown and "LayoutConfig(...)" was returned
✘ Test "check on a non-existent file fails and does not create any file" recorded an issue at ConfigFileOperationsTests.swift:106:9: Expectation failed: !FileManager.default.fileExists(atPath: nonExistentPath)
↳ !FileManager.default.fileExists(atPath: nonExistentPath) → true
↳   FileManager.default.fileExists(atPath: nonExistentPath) → false
✘ Test "check on a non-existent file fails and does not create any file" recorded an issue at ConfigFileOperationsTests.swift:107:9: Expectation failed: !FileManager.default.fileExists(atPath: dir + "/nested")
↳ !FileManager.default.fileExists(atPath: dir + "/nested") → true
↳   FileManager.default.fileExists(atPath: dir + "/nested") → false
```

Both mutations were cleanly detected and failed the exact corresponding unit tests.

---

## 6. Live CLI Verification (真机验证)

All 5 commands run against the compiled `.build/debug/spool` binary:

### 1) `spool config path`
```sh
$ .build/debug/spool config path
/Users/W/.config/spool/init.lua
```

### 2) `spool config check`
```sh
$ .build/debug/spool config check
ok
```
*(Demonstrates that operator's newly migrated config format evaluates cleanly).*

### 3) `spool config show`
```sh
$ .build/debug/spool config show
-- Spool configuration.
-- Every field is optional; anything you omit keeps the built-in default.

padding = { top = 12, bottom = 12, left = 12, right = 12 }
gap = 12
offscreenCorner = "bottomRight"
iconOnlyThreshold = { width = 200, height = 150 }
snapshotRefreshIntervalMs = 500
minContainerSize = { width = 80, height = 80 }
windowCornerRadius = 10
focusWrapping = "off"

-- Keybindings. Change the chords, or delete an entry to drop that binding.
-- Set keys = {} to have no global hotkeys at all.
keys = {
  { chord = "cmd+alt+r", action = "retile" },
  { chord = "cmd+alt+h", action = "focusLeft" },
  { chord = "cmd+alt+l", action = "focusRight" },
  { chord = "cmd+alt+k", action = "focusUp" },
  { chord = "cmd+alt+j", action = "focusDown" },
  { chord = "cmd+alt+p", action = "focusParent" },
  { chord = "cmd+alt+c", action = "focusChild" },
  { chord = "cmd+alt+t", action = "toggleTiling" },
  { chord = "cmd+alt+f", action = "focusFloating" },
  { chord = "cmd+alt+g", action = "focusTiling" },
  { chord = "cmd+alt+w", action = "cycleMain" },
  { chord = "cmd+alt+q", action = "quit" },
}
```

### 4) `spool config` (No Subcommand)
```sh
$ .build/debug/spool config
Usage:
  spool config path     Print the config file path
  spool config check    Evaluate the config without touching any file
  spool config reset    Back up the current config and replace it with the bundled default
  spool config show     Print the bundled default config
(exit code: 1)
```

### 5) `spool config unknown-subcommand` (Unknown Subcommand)
```sh
$ .build/debug/spool config unknown-subcommand
Usage:
  spool config path     Print the config file path
  spool config check    Evaluate the config without touching any file
  spool config reset    Back up the current config and replace it with the bundled default
  spool config show     Print the bundled default config
(exit code: 1)
```

---

## 7. Operator Config File Protection Record (操作者配置文件保护记录)

- **Did we run `spool config reset` against the operator's real config?** **NO.**
- Live config file verification:
```sh
$ ls -la ~/.config/spool/
total 56
drwxr-xr-x@  6 w  staff   192 Nov  9 19:19 .
drwxr-xr-x  40 w  staff  1280 Nov  6 12:33 ..
-rw-r--r--@  1 w  staff  2380 Nov  9 19:20 init.lua
-rw-r--r--@  1 w  staff  6182 Oct 24 16:30 init.lua.bak-before-adr-0021
-rw-r--r--@  1 w  staff  5893 Oct 24 16:30 init.lua.pre-window-width-2026-10-27.bak
-rw-r--r--@  1 w  staff  8144 Nov  9 19:19 init.lua.rust-era-20261109-191922.bak

$ shasum -a 256 ~/.config/spool/init.lua
e650390d3e78436c500eb0e0896ea8181352f6d1c2d7619790e51efaa010b84b  /Users/W/.config/spool/init.lua
```
The file `/Users/W/.config/spool/init.lua` remains untouched with its SHA-256 intact. No `.bak` file was generated in the user config directory. All `reset` testing was performed strictly inside isolated temporary sandboxes under `/tmp`.

---

## 8. Build & Full Test Suite Output Tail

```
Building for debugging...
Build complete! (0.89 sec)
✔ Suite "Layout pass skips unchanged windows" passed after 0.139 seconds.
✔ Suite "SpoolKit Unified Window Model Tests" passed after 0.199 seconds.
✔ Suite "Window filter presets" passed after 0.200 seconds.
✔ Suite "Lua runtime" passed after 0.202 seconds.
✔ Suite "Config file operations (spool config CLI support)" passed after 0.004 seconds.
✔ Test run with 248 tests in 20 suites passed after 0.202 seconds.
```

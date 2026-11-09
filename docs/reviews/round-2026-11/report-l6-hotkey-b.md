# L6a — Hotkeys driven by the configured `keys` (worker b)

Worktree: `/Users/W/.orca/workspaces/spool/l6-hotkey-b`, branch `wxxxcxx/l6-hotkey-b`
Base: `c177ad6` (main) → HEAD: `d118ed5`

---

## 0. Summary of the change

Hardcoded key codes are gone. `Sources/SpoolCore/GlobalHotkeyManager.swift` no longer
contains `mapKeyCodeToAction`; the twelve chords now come from `LayoutConfig.keyBindings`,
which is parsed from the `keys` table of `~/.config/spool/init.lua`.

New / changed files:

| File | What |
| :--- | :--- |
| `Sources/SpoolKit/Config/KeyBinding.swift` **(new)** | `HotkeyAction` (12 cases, `String` raw values) and `KeyBinding` (`chord` + `action`), both pure data, both `Codable`. |
| `Sources/SpoolCore/KeyBindingTable.swift` **(new)** | The `(modifiers, keyCode) → Action` lookup, plus the two platform-flags → `KeyModifiers` conversions. |
| `Sources/SpoolCore/GlobalHotkeyManager.swift` | `mapKeyCodeToAction` deleted; `setBindings(_:)` added; tap callback and local monitor match on the table; `start()` prints the real chord list. |
| `Sources/SpoolKit/Config/LuaConfigFile.swift` | `readKeyBindings` reads `keys` inside `parseLua`; `LayoutConfig.parseKeyBindings(_:chunkName:)` convenience added. |
| `Sources/SpoolKit/Config/LuaRuntime.swift` | Two new accessors: `checkedStringField(_:in:index:)` and `tableEntryKind(ofTable:index:)`, plus `tableHasAnyKey(named:)`. All stack-balanced. |
| `Sources/SpoolKit/Config/KeyChord.swift` | `Codable` conformance as a single string value (needed so `LayoutConfig` stays `Codable`). |
| `Sources/SpoolKit/Models/LayoutConfig.swift` | New `keyBindings: [KeyBinding]` field, coded under the wire name `keys`; hand-written `encode(to:)`. |
| `Tests/SpoolKitTests/KeyBindingTests.swift` **(new)** | 26 tests, all pure data. |
| `Tests/SpoolKitTests/LayoutConfigTestSupport.swift` **(new)** | `clearingKeyBindings` helper, see §1.3. |
| `Tests/SpoolKitTests/{LuaConfigTests,LayoutConfigTests,ConfigFileOperationsTests}.swift` | 4 existing assertions adjusted, see §1.3. |

---

## 1. The decisions the task asked me to justify

### 1.1 §2.2 — Option A: `HotkeyAction` lives in `SpoolKit`, `SpoolCore` converts

I chose **Option A**, the one the task leaned toward.

`Sources/SpoolKit/Config/KeyBinding.swift` defines `HotkeyAction` with the twelve cases and
`String` raw values (`"focusLeft"` etc). `Sources/SpoolCore/GlobalHotkeyManager.swift` gets
two conversion initializers/properties:

- `GlobalHotkeyManager.Action.init(_ hotkeyAction: HotkeyAction)` — configured → domain
- `GlobalHotkeyManager.Action.hotkeyAction` — domain → configured

Why A and not B:

1. The dependency arrow is `SpoolCore → SpoolKit`. Option B would move a Spool-domain
   concept (`quit`, `toggleFloating`) *down* into the infrastructure library, so `SpoolKit`
   would start describing window-manager behaviour. `SpoolKit`'s job today is macOS
   bridging, domain data types, and the config file; "what Spool can do to windows" is not
   that.
2. The config parser genuinely needs a closed set of action names to validate `action = "…"`
   against, and it lives in `SpoolKit`. Option A gives it exactly the minimum it needs (a
   list of names) and nothing more.
3. The cost of A — a twelve-line switch — is paid once, and it is fully covered: the test
   `everyActionConverts` walks `HotkeyAction.allCases` through both directions. Adding a
   case to `HotkeyAction` without adding it to `Action` (or vice versa) is a compile error
   in the `switch`, so the two enums cannot drift silently.

The double definition is real duplication of twelve *names*, not of logic.

### 1.2 §2.3 — `keys` is a `LayoutConfig` field, read inside `parseLua`

`keys` became `LayoutConfig.keyBindings: [KeyBinding]`, filled by a new private
`readKeyBindings(_:)` called from `parseLua`. `LayoutConfig.parseKeyBindings(_:chunkName:)`
exists too, but it is a one-line wrapper: `try parseLua(...).keyBindings`.

Why the field rather than a standalone parser:

1. The task's hard requirement is that a bad `keys` entry makes the **whole configuration**
   fall back, exactly like a bad `gap`. That is a property of *the single evaluation*, and
   `LayoutConfig.load(from:)` already owns the whole-file fallback
   (`catch … return .default`). A separate parser would be a second entry point that could
   disagree with the loader — `spool config check` would say "ok" for a file the daemon then
   half-accepts.
2. One Lua evaluation. Two parsers would mean evaluating the user's chunk twice, doubling
   the evaluation budget cost and allowing the two results to differ if the chunk is
   non-deterministic (`os.time()` is available in the sandbox).
3. `parseKeyBindings` still exists because a test (or `GlobalHotkeyManager` wiring) that
   only cares about bindings should not have to spell out nine layout fields. It delegates,
   so it cannot differ.

Order in the returned array is the order in the file. `readKeyBindings` reads entries
`1…tableLength("keys")`.

Error rules as implemented (all of them reject the whole chunk):

| Input | Result |
| :--- | :--- |
| `keys` absent | `[]` (legal) |
| `keys = {}` | `[]` (legal) |
| `keys = nil` | `[]` (legal — Lua does not distinguish absent from nil) |
| `keys` not a table (`keys = 3`) | type error |
| map-shaped `keys = { retile = "…" }` | error (would otherwise read as zero entries) |
| entry not a table (`keys = { "cmd+alt+h" }`) | error |
| `chord` missing | error, names `keys[i].chord` |
| `chord` non-string | error, names the Lua type found |
| `chord` unparseable | error, names the offending text and the `KeyChordError` |
| `action` missing / non-string | error |
| `action` unknown | error, names the text and lists all twelve accepted names |
| same chord twice | error, names both positions |

`keys = {}` and "absent" both give an empty list, so **no bindings means no hotkeys**, which
is §2.5's first behavioural requirement.

### 1.3 Deviation I had to make: `LayoutConfig.default` has no bindings, the bundled file has twelve

`LayoutConfig.default` (the built-in fallback) has `keyBindings == []`.
`Sources/SpoolKit/Resources/default.lua` still lists the twelve chords.

This is forced by the whole-file fallback rule combined with `keys = {}`: if the built-in
default carried twelve chords, a user writing `keys = {}` to disable everything would get
the twelve chords back the moment anything else in the file was wrong — and worse, a user
who *deleted* the `keys` block would silently regain interception of `⌥⌘H`. With an empty
built-in default:

- fresh install → `init.lua` is created as a copy of `default.lua` → twelve chords (today's
  behaviour preserved);
- `keys = {}` or no `keys` block → genuinely no hotkeys;
- any config error → the empty built-in default → no hotkeys (fail safe, no stuck keys).

Consequence: `LayoutConfig.parseLua(bundledDefaultSource()) != LayoutConfig.default` on the
`keyBindings` field only. Four existing assertions compared the whole struct
(`LuaConfigTests:84/351/391/440`, `LayoutConfigTests:194`, `ConfigFileOperationsTests:104/203`);
they now compare `config.clearingKeyBindings == LayoutConfig.default` and assert
`keyBindings.count == 12` separately. The helper lives in
`Tests/SpoolKitTests/LayoutConfigTestSupport.swift`. This is a test-side change only; no
layout-field semantic changed.

### 1.4 §2.3 — duplicate chord: reject the whole file

I chose **reject**, not first-wins and not last-wins.

Reason: a duplicate is the one case where the two entries cannot both hold. Any
keep-one rule silently drops an action the user wrote and never says so — the exact
failure mode the whole-file fallback rule exists to prevent, and inconsistent with the
other fields, where a present-but-illegal value also rejects the file rather than degrading
quietly. Rejecting also tells the user *which two positions* clash:
`keys[2].chord "alt+cmd+h" is already bound at keys[1]; each chord can appear once`.

```sh
# decided
# reject whole file on duplicate chord
```

`KeyBindingTable` still keeps the **first** entry for a duplicate, because a caller can
build `[KeyBinding]` by hand (JSON config, test) and must not get an arbitrary winner. The
loader never produces duplicates, so the two rules never disagree in practice.

### 1.5 §2.4 — where the modifier conversions live

`Sources/SpoolCore/KeyBindingTable.swift`:

```swift
extension KeyModifiers {
    init(cgEventFlags flags: CGEventFlags)
    init(nsEventFlags flags: NSEvent.ModifierFlags)
}
```

In `SpoolCore`, so `CGEventFlags` / `NSEvent.ModifierFlags` never appear in `SpoolKit`'s
public API (`AGENTS.md` §3.1). `KeyModifiers` in `SpoolKit` is untouched apart from the new
`Codable`-free additions — it still only knows its four bits.

Both conversions keep only `command` / `option` / `control` / `shift` and drop everything
else the platform reports (`capsLock`, `function`, `numericPad`, `help`, …), so a stray Caps
Lock state cannot defeat an otherwise exact chord.

The event-layer matcher is `KeyBindingTable` (`SpoolCore`, internal), which is
`Sendable`, immutable, and stored in a `let`, so the C event-tap callback reads it from the
tap thread with no lock and without touching main-actor state. `GlobalHotkeyManager`
captures an immutable snapshot of it in the `@Sendable` handler on every `setBindings` /
`start`.

---

## 2. §5 — the two `AppDelegate` questions (must be answered; not touched)

### 2.1 Does `Sources/SpoolApp/AppDelegate.swift` still compile?

**Yes — it compiles, and it is now silently dead.**

`swift build` succeeds (the whole package, including both `.executableTarget`s):

```
[267 / 275] SpoolCore-product
[271 / 275] SpoolApp-product
Build complete! (10.08 sec)
```

Why nothing broke: `AppDelegate.setupGlobalHotkeys()` (`Sources/SpoolApp/AppDelegate.swift:288-328`)
only touches three things — `GlobalHotkeyManager.shared`, `hotkeys.onAction = { … switch action { … } }`,
and `hotkeys.start()`. It never mentioned `mapKeyCodeToAction` (the hardcoded map lived
*inside* the manager), so deleting that map does not affect it, and both `Action` (unchanged)
and `start()` (unchanged signature) still exist.

Why it is now dead: nothing calls `setBindings(_:)`. The manager starts with
`bindingTable == .empty`, so the tap is created and every keystroke passes through. No
compile error, no runtime error, no log line that says anything is wrong — the app just has
no hotkeys. **This is the one thing L6b cannot skip.**

### 2.2 Who should pass the config's bindings into `GlobalHotkeyManager`?

**Both, and they need different sources — so the wiring belongs in each process's own
startup, not in `SpoolCore`.**

Reasoning from what each process actually owns today:

- `GlobalHotkeyManager` is `@MainActor`, uses `NSEvent.addLocalMonitorForEvents` and
  `CGEvent.tapCreate(.cgSessionEventTap)`. That is a menu-bar-app-shaped object.
- `Sources/spool/Server.swift:57` and `Sources/SpoolApp/AppDelegate.swift:35` each call
  `LayoutConfig.load()` independently today — the daemon owns the coordinator's config, the
  app owns its own copy. Neither shares config with the other, and the daemon does not
  currently create any hotkeys at all (`grep -rn "hotkey\|Hotkey" Sources/spool/
  → no hits`).
- `Sources/spool/main.swift` and `Server.swift` are out of scope for this task *and* for
  L6a's brief; and the daemon is the process that survives when the menu-bar app is closed.

Concretely, L6b should:

1. **`SpoolApp` (menu bar) — required.** It already owns `GlobalHotkeyManager`. Add, right
   before `hotkeys.start()` in `setupGlobalHotkeys()`:
   `hotkeys.setBindings(LayoutConfig.load().keyBindings)`. The config is already loaded
   once at `applicationDidFinishLaunching` for the coordinator, so L6b should thread that
   one `LayoutConfig` value into `setupGlobalHotkeys(_ config: LayoutConfig)` rather than
   loading the file twice.
2. **`spool` (daemon) — needed for the headless case, and it is not a duplicate of (1).**
   If the user runs `spool` as the daemon and never launches `SpoolApp`, no process creates a
   hotkey tap. Adding `GlobalHotkeyManager.shared.setBindings(config.keyBindings)` +
   `.start()` in `SpoolServer.start()`'s main-actor `Task` (next to
   `TilingCoordinator(config:)`) makes the daemon self-sufficient. `GlobalHotkeyManager`
   already lives in `SpoolCore`, which the daemon links, so this needs no new dependency.

The risk of doing both is two taps in the *same session* when both processes run: each would
suppress the event, so the action fires twice (once per process) — and
`TilingCoordinator` is not idempotent for e.g. `focusLeft`. So L6b must pick **one owner at
runtime**, not both unconditionally. The natural rule, matching how `SpoolApp` already
behaves (`IPCClient.isDaemonRunning()` → delegate to the daemon, else run the coordinator
locally), is:

- daemon running → the daemon owns the tap, `SpoolApp` does **not** call `start()`;
- no daemon → `SpoolApp` owns the tap.

That rule is a separate design decision and is **not** implemented here.

---

## 3. The ten required tests, one by one

All in `Tests/SpoolKitTests/KeyBindingTests.swift` unless noted. Suite: `Configured key bindings`.

| # | Requirement | Test | What it asserts |
| :-- | :--- | :--- | :--- |
| 1 | 12-action string round trip | `everyActionNameRoundTrips` | For all twelve: `HotkeyAction(rawValue:)` succeeds, `rawValue` and `description` give the input back. Also asserts the twelve names are distinct and `allCases.count == 12`. Plus `everyActionConverts`: every `HotkeyAction` → `GlobalHotkeyManager.Action` → back equals itself. |
| 2 | Unknown action name → whole-file fallback | `unknownActionNameRejectsWholeConfig` | `parseLua` throws `LuaRuntimeError` whose message contains `nosuchaction` and `keys[1].action`; `load(fromSource:)` returns exactly `LayoutConfig.default`; and the `gap = 30` in the same chunk did **not** survive (`gap == default.gap`). |
| 3 | Legal `keys` with 3 entries | `legalKeysTableParsesThreeBindings` | `parseKeyBindings` returns 3 in file order; each is checked against its `kVK_*` constant, modifier set, `keyName`, and action (one of them is `ctrl+shift+left`, i.e. not the default modifier pair). Also `parseLua(...).keyBindings ==` the same list, with `gap = 7` at the same time. |
| 4 | Illegal `chord` → fallback | `invalidChordRejectsWholeConfig` | `cmd+nosuchkey` throws with the offending text and `keys[1].chord`; `load(fromSource:)` == default. Also covers the other half — an unknown *modifier* (`hyper+h`) — which must fall back the same way. |
| 5 | `chord` field missing | `missingChordRejectsWholeConfig` | `{ action = "retile" }` throws mentioning `keys[1].chord` and "missing"; `load(fromSource:)` == default. |
| 6 | `action` field missing | `missingActionRejectsWholeConfig` | `{ chord = "cmd+alt+h" }` throws mentioning `keys[1].action` and "missing"; `load(fromSource:)` == default. |
| 7 | `keys = {}` is legal | `emptyKeysTableIsLegal` | `keyBindings.isEmpty`, and `gap = 30` / `focusWrapping = "force"` / `backdropSpread == 15` all still applied — proving this is not the fallback path. `load(fromSource:)` agrees. |
| 8 | `keys` absent | `absentKeysYieldsEmptyList` | Absent, empty chunk, and explicit `keys = nil` all give `[]`; `gap = 30` still applied. |
| 9 | Duplicate chord | `duplicateChordRejectsWholeConfig` | `cmd+alt+h` and `option+command+h` (same chord, different spelling) → throws naming `keys[2].chord` and `keys[1]`; `load(fromSource:)` == default. Plus `tableKeepsFirstEntryForDuplicateChord` pins the table's own first-wins rule for hand-built lists. |
| 10 | Shipped `default.lua` parses | `bundledDefaultBindingsParse` | Reads `BundledDefaultConfig.text()` (the packaged resource) and asserts all twelve chord+action pairs by value (`KeyChord ==`, not string equality, because the canonical render order is `alt+cmd+r`), plus `Set(actions).count == 12` and `Set(chords).count == 12`. |

Extra coverage added beyond the ten (all pure data):

- `exactMatchFires`, `extraModifierDoesNotMatch`, `missingModifierDoesNotMatch`,
  `wrongKeyDoesNotMatch` — the exact-match rule of §2.5.
- `emptyTableMatchesNothing` — no bindings → nothing matches, `summary == "(none)"`.
- `summaryListsEveryChord` — the `start()` log line lists all twelve.
- `cgEventFlagsConvert`, `nsEventFlagsConvert`, `conversionsAgree` — the two flag
  conversions, including that `capsLock` / `function` are dropped.
- `managerUsesConfiguredBindings` — `setBindings` installs the table and `setBindings([])`
  clears it, without ever calling `start()` (so no tap is created).
- `bindingRoundTripsThroughJSON`, `configRoundTripsThroughJSONWithKeys`,
  `jsonDecodingRejectsUnknownAction`, `jsonDecodingRejectsBadChord` — the `Codable` path,
  and that the wire name is `keys`, not `keyBindings`.

---

## 4. Mutation testing (§6) — three mutations, three red tests

Each mutation was applied to a copy, the suite run, and the file restored. `grep -c MUTATION`
on both mutated files is `0` after restoring, and the suite is green again.

### Mutation 1 — "one extra modifier still matches"

Changed `KeyBindingTable.action` from an exact dictionary lookup to a subset scan
(`chord.modifiers.isSubset(of: modifiers) && chord.keyCode == keyCode`).

Result: **red.**

```
✘ Test "one extra modifier does not match" recorded an issue at KeyBindingTests.swift:314:9:
    Expectation failed: table.action(modifiers: [.command, .option, .shift], keyCode: UInt16(kVK_ANSI_H)) == nil
✘ Test "one extra modifier does not match" recorded an issue at KeyBindingTests.swift:315:9:
    Expectation failed: table.action(modifiers: [.command, .option, .control], keyCode: UInt16(kVK_ANSI_H)) == nil
✘ Test run with 295 tests in 22 suites failed after 0.204 seconds with 2 issues.
```

`extraModifierDoesNotMatch` is the only test that catches this mutation.
`missingModifierDoesNotMatch` still passes under it: with the chord's modifiers treated as a
subset of the event's, an event carrying *fewer* modifiers (`{cmd}` against a `{cmd, alt}`
chord) is not a superset, so it still does not match. The two directions are therefore
guarded by two different tests, and only the superset one was missing before this task.

### Mutation 2 — "an unknown action name is ignored instead of erroring"

Replaced the `guard let action = HotkeyAction(rawValue:) else { throw … }` in
`readKeyBindings` with `else { continue }`.

Result: **red.**

```
✘ Test "an unknown action name rejects the whole configuration" recorded an issue at
    KeyBindingTests.swift:95:9: Expectation failed: an error was expected but none was thrown
    and "LayoutConfig(padding: …gap: 30.0, spread: 15.0…) " was returned
✘ Test "an unknown action name rejects the whole configuration" recorded an issue at
    KeyBindingTests.swift:107:9: Expectation failed: LayoutConfig.load(fromSource: source) == LayoutConfig.default
✘ Test "an unknown action name rejects the whole configuration" recorded an issue at
    KeyBindingTests.swift:108:9: Expectation failed: LayoutConfig.load(fromSource: source).gap == LayoutConfig.default.gap
✘ Test run with 295 tests in 22 suites failed after 0.235 seconds with 3 issues.
```

Note the third assertion did its job: the mutated build returned a config with `gap = 30`
surviving, i.e. a partial apply — exactly the failure the whole-file rule forbids.

### Mutation 3 — "duplicate chord silently overwrites"

Replaced the duplicate check with `bindings.removeAll { $0.chord == chord }` before the
append (last-wins).

Result: **red.**

```
✘ Test "a chord bound twice rejects the whole configuration" recorded an issue at
    KeyBindingTests.swift:264:9: Expectation failed: an error was expected but none was thrown
    and "LayoutConfig(…gap: 30.0, spread: 15.0…)" was returned
✘ Test "a chord bound twice rejects the whole configuration" recorded an issue at
    KeyBindingTests.swift:275:9: Expectation failed: LayoutConfig.load(fromSource: source) == LayoutConfig.default
✘ Test run with 295 tests in 22 suites failed after 0.213 seconds with 2 issues.
```

### Was any mutation all-green?

**No.** All three mutations turned at least one test red, so all three behaviours are
guarded. I added `extraModifierDoesNotMatch` specifically because I expected mutation 1 to
be unguarded: before this task no test distinguished "modifier sets are equal" from
"the configured set is a subset of the pressed one". With the mutation in place that test
is the only one that fails, which confirms it was needed.

For completeness, the earlier draft of `bundledDefaultBindingsParse` failed for a reason
unrelated to behaviour: it compared `chord.description` against the file's spelling
(`cmd+alt+r`), while `KeyChord.description` renders `alt+cmd+r`. It now compares `KeyChord`
values. The canonical string form is not the file's string form.

---

## 5. Verification

### `swift build` (clean checkout of this commit)

```
$ rm -rf .build && swift build
[267 / 275] SpoolCore-product
[271 / 275] SpoolApp-product
Build complete! (10.08 sec)
```

No warnings.

### `swift test`

```
$ swift test
✔ Suite "Lua runtime" passed after 0.203 seconds.
✔ Test run with 295 tests in 22 suites passed after 0.203 seconds.
```

Baseline was 269 tests. Now 295: `+26` in the new `KeyBindingTests` suite (one of the new
tests, `managerUsesConfiguredBindings`, was added after the first green run). The four
modified assertions in the old suites did not change their count.

### `git status --porcelain`

```
(empty)
```

### Commit

```
d118ed5e52f03ef491bc84498d63978511205169
Drive the global hotkeys from the configured keys
```

### `git diff --name-only c177ad6..HEAD`

```
Sources/SpoolCore/GlobalHotkeyManager.swift
Sources/SpoolCore/KeyBindingTable.swift
Sources/SpoolKit/Config/KeyBinding.swift
Sources/SpoolKit/Config/KeyChord.swift
Sources/SpoolKit/Config/LuaConfigFile.swift
Sources/SpoolKit/Config/LuaRuntime.swift
Sources/SpoolKit/Models/LayoutConfig.swift
Tests/SpoolKitTests/ConfigFileOperationsTests.swift
Tests/SpoolKitTests/KeyBindingTests.swift
Tests/SpoolKitTests/LayoutConfigTestSupport.swift
Tests/SpoolKitTests/LayoutConfigTests.swift
Tests/SpoolKitTests/LuaConfigTests.swift
```

`Sources/SpoolApp/` and `Sources/spool/` are **not** in the list — untouched, as required.

---

## 6. Real-machine verification

The brief said to read `~/.config/spool/init.lua` first and confirm it is the new format.
It is:

```
$ wc -c ~/.config/spool/init.lua
    2380 /Users/W/.config/spool/init.lua
$ grep -c "chord = " ~/.config/spool/init.lua
12
```

`spool config check` on the live file:

```
$ swift run spool config check
Build complete! (0.34 sec)
ok
exit=0
```

I then parsed the real file through `LayoutConfig.parseLua` from a throwaway test (deleted
afterwards; `git status` clean):

```
PROBE path=/Users/W/.config/spool/init.lua bytes=2380 bindings=12
PROBE summary=alt+cmd+r (retile), alt+cmd+h (focusLeft), alt+cmd+l (focusRight), alt+cmd+k (focusUp),
              alt+cmd+j (focusDown), alt+cmd+p (focusParent), alt+cmd+c (focusChild),
              alt+cmd+t (toggleTiling), alt+cmd+f (focusFloating), alt+cmd+g (focusTiling),
              alt+cmd+v (toggleFloating), alt+cmd+q (quit)
```

That is the exact string `GlobalHotkeyManager.start()` would print with this config.

**I did not start the daemon and did not press any shortcut**, as the brief required
(pressing one would rearrange the live window layout). So the `CGEventTap` path itself is
**not** exercised on real hardware by me: what is verified is the parse, the table the tap
reads, and the log line. Nothing was written to `/tmp` beyond this report and the two
one-line build/test tails; no unbounded redirect, no `tail -f`.

`df -h /System/Volumes/Data` at the end: `460Gi 307Gi 91Gi 78%` — free space unchanged
within 1 GiB of the start of this task.

---

## 7. What is left for L6b

1. Wire `setBindings` + `start()` — §2.2 above. Without it the app builds and has no hotkeys.
2. Decide the single runtime owner (daemon vs menu-bar app) so the action cannot fire twice.
3. Optional, operator-facing: mention in `docs/HANDOVER.md` that `keys` is now live and that
   an empty built-in default means a broken config turns hotkeys *off* rather than on.

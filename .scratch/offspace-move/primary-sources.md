# Off-Space window frames: primary-source research

Scope: reading/writing the frame (position/size) of another app's window that lives on a **non-current
Mission Control Space** on macOS 26/27, and which private SkyLight (SLS) paths can do it from an ordinary
(SIP-on, non-scripting-addition) process.

Method: read-only source review of four shipping projects at the commits below, plus their docs, issue
threads and commit messages. No experiments were run; nothing on this machine's desktop was touched.
All files below were fetched on **2026-11-25**. GitHub was reachable (github.com, raw.githubusercontent.com,
api.github.com), so no claim here is from memory.

Pinned commits:

| project | commit | date | note |
|---|---|---|---|
| yabai (`asmvik/yabai`, redirect from `koekeishiya/yabai`) | `477e859d26dd4489095c55057692abfe809e7502` | 2026-11-24 | master |
| AeroSpace (`nikitabobko/AeroSpace`) | `d69a64d833ca2cfe0e088cfae8e5e9751ec9eff3` | 2026-11-24 | master |
| Hammerspoon (`Hammerspoon/hammerspoon`) | `f3928953b584a91ed74d0402ddd6dfb2f9b97629` | 2026-11-22 | master |
| AltTab (`lwouis/alt-tab-macos`) | `950c1a4e749aef53637bf2833b4a09328cdbce8e` | 2026-11-17 | master |

**Version naming correction.** yabai's own version table maps macOS major 27 to `goldengate` and 26 to
`tahoe` (`src/workspace.h:4-11`). All "macOS 27" evidence below (yabai issue #2853 on 27.3 beta 2, AltTab's
"measured on macOS 27.0.1") is about that OS, not Tahoe.

---

## 1. Claim table

### 1.1 AX enumeration is Space-scoped

| claim | source | confidence |
|---|---|---|
| `AXWindows` returns only windows visible on active Spaces; windows on inactive Spaces are not returned | AeroSpace `Sources/AppBundle/util/accessibility.swift:272-277` — https://github.com/nikitabobko/AeroSpace/blob/d69a64d833ca2cfe0e088cfae8e5e9751ec9eff3/Sources/AppBundle/util/accessibility.swift#L272-L277 | high (code comment, matches its `refreshAndGetAliveWindowIds` behaviour) |
| "MacOS API does not return AXUIElementRef of windows on inactive spaces" | yabai `src/window_manager.c:1665-1667` — https://github.com/asmvik/yabai/blob/477e859d26dd4489095c55057692abfe809e7502/src/window_manager.c#L1665-L1671 | high (code comment) |
| `hs.window.allWindows()` "can only return windows in the current Mission Control Space"; "Some windows will not be reported by OSX — e.g. things that are on different Spaces" | Hammerspoon `extensions/window/window.lua:69-70`, `:83` — https://github.com/Hammerspoon/hammerspoon/blob/f3928953b584a91ed74d0402ddd6dfb2f9b97629/extensions/window/window.lua#L69-L83 | high (shipped documentation) |
| An AX reference "can only be retrieved when the space that the window is visible on, is active" | yabai `doc/yabai.asciidoc:585-593` (current master) — https://github.com/asmvik/yabai/blob/477e859d26dd4489095c55057692abfe809e7502/doc/yabai.asciidoc#L585-L593 | high (shipped man page) |
| Windows on a non-visible Space are classified `.invisible` precisely because they are absent from `AXWindows` but still present in the WindowServer | AeroSpace `Sources/AppBundle/tree/MacApp.swift:358-365`, `Sources/AppBundle/tree/tombstones.swift:6-9` — https://github.com/nikitabobko/AeroSpace/blob/d69a64d833ca2cfe0e088cfae8e5e9751ec9eff3/Sources/AppBundle/tree/MacApp.swift#L358-L365 | high (code) |
| `kAXFocusedWindow` and `kAXMainWindow` are **not** Space-filtered (the only two window attributes that name an off-Space window for free) | AltTab `src/windowserver/README.md:40-44` — https://github.com/lwouis/alt-tab-macos/blob/950c1a4e749aef53637bf2833b4a09328cdbce8e/src/windowserver/README.md#L40-L44 | medium-high (maintainer's reverse-engineering notes, consistent with yabai's brute-force excluding those two) |

### 1.2 Getting an AX element for an off-Space window

| claim | source | confidence |
|---|---|---|
| You can synthesise an AX element for an off-Space window by brute-forcing `_AXUIElementCreateWithRemoteToken` over sequential element ids | yabai `src/window_manager.c:1665-1710` — https://github.com/asmvik/yabai/blob/477e859d26dd4489095c55057692abfe809e7502/src/window_manager.c#L1665-L1710 | high (code) |
| Token layout is 0x14 bytes: pid `@0x0`, constant `0x636f636f` `@0x8`, element id `@0xc` | same, and decodism's original snippet: https://github.com/lwouis/alt-tab-macos/issues/1324#issuecomment-2631035482 | high (two independent implementations) |
| The technique is used from a normal daemon process (no scripting addition, SIP-on) | yabai's workaround lives in `window_manager_add_existing_application_windows`, not in `src/osax/payload.m`; CHANGELOG 7.1.7 — https://github.com/asmvik/yabai/blob/477e859d26dd4489095c55057692abfe809e7502/CHANGELOG.md#L106-L111 | high |
| AltTab (a SIP-on, notarised app) uses the same brute force for "other-Space" elements, sharing a 250 ms budget, and caches elements | AltTab `src/windowserver/WindowElementAcquisition.swift:1-13`, `WindowAcquisitionPolicy.swift` — https://github.com/lwouis/alt-tab-macos/blob/950c1a4e749aef53637bf2833b4a09328cdbce8e/src/windowserver/WindowElementAcquisition.swift#L1-L13 | high |
| `_AXUIElementGetWindow` is element→wid only; there is no wid→element API | AltTab `src/windowserver/README.md:36-40` — https://github.com/lwouis/alt-tab-macos/blob/950c1a4e749aef53637bf2833b4a09328cdbce8e/src/windowserver/README.md#L36-L40 | high (RE note, matches both codebases) |
| The brute force does **not** always succeed (some apps' windows stay unresolvable until their Space is shown) | yabai issue #2833 (open, 2026-10-03) — https://github.com/asmvik/yabai/issues/2833 ; yabai docs "for most applications and windows this will work" | medium (single detailed report + documented caveat) |

### 1.3 AX frame writes

| claim | source | confidence |
|---|---|---|
| `window_manager_move_window` / `resize_window` are plain `AXUIElementSetAttributeValue(kAXPosition/kAXSize)` and **ignore the return value** | yabai `src/window_manager.c:417-435` — https://github.com/asmvik/yabai/blob/477e859d26dd4489095c55057692abfe809e7502/src/window_manager.c#L417-L435 | high (code) |
| yabai deliberately **never flushes frame writes to a view whose Space is not visible**; it marks `VIEW_IS_DIRTY` and writes later, when the Space becomes visible | yabai `src/view.c:850-858` and `src/space_manager.c:453-457` — https://github.com/asmvik/yabai/blob/477e859d26dd4489095c55057692abfe809e7502/src/view.c#L850-L858 | high (code) |
| Before v7.1.7 yabai's docs said: for windows on inactive Spaces without an AX reference, "yabai window commands will NOT WORK for these windows" | removed text in commit `15995ae` — https://github.com/asmvik/yabai/commit/15995ae1429852bfa37b356f27da8a06d0337df5 (doc hunk) | high (the text existed; it was removed once AX refs could be synthesised) |
| Even today, a window resolved by brute force on an inactive Space "tiles when its space is focused" — i.e. yabai still defers layout to Space activation | yabai issue #2833 — https://github.com/asmvik/yabai/issues/2833 | medium (report; the deferral itself is visible in `view_flush`) |
| AX writes can return success and do nothing even for a window on the **current** Space, when the cached element is stale | yabai issue #2836 (open, macOS 27.0.1) — https://github.com/asmvik/yabai/issues/2836 | medium (single very detailed report; "`--move abs` returned exit 0 and still did not move") |
| Hammerspoon's `hs.window:setFrame` is the same AX write path (size→position→size, `AXEnhancedUserInterface` off/on), returns `void`, no error reporting, no Space awareness | Hammerspoon `Hammerspoon/HSuicore.m:748-781` — https://github.com/Hammerspoon/hammerspoon/blob/f3928953b584a91ed74d0402ddd6dfb2f9b97629/Hammerspoon/HSuicore.m#L748-L781 | high (code) |
| **No** primary source directly measures `AXUIElementSetAttributeValue(kAXPosition)` on a window known to be on a non-current Space and reports the result | — | UNVERIFIED (see §4) |

### 1.4 Moving a window to another Space (private WindowServer paths)

| claim | source | confidence |
|---|---|---|
| `SLSMoveWindowsToManagedSpace` is declared **`void`** — it cannot report failure | yabai `src/misc/extern.h:63`; Hammerspoon `extensions/spaces/private.h:13` | high |
| Since macOS 14.5 the plain `SLSMoveWindowsToManagedSpace` call stopped working; both projects switched to a compat-ID trick: `SLSSpaceSetCompatID(sid, 0x79616265)` + `SLSSetWindowListWorkspace([wid], 0x79616265)`, then clear the compat id | yabai `src/space_manager.c:679-683`, `src/workspace.m:17-26`; Hammerspoon `extensions/spaces/libspaces.m:183-190` — https://github.com/Hammerspoon/hammerspoon/blob/f3928953b584a91ed74d0402ddd6dfb2f9b97629/extensions/spaces/libspaces.m#L183-L190 | high (two independent implementations; `0x79616265` = ASCII "yabe") |
| That compat-ID path is executed from Hammerspoon's own process, which is SIP-on and has no Dock injection — i.e. it needs no scripting addition | Hammerspoon `extensions/spaces/libspaces.m:156-200` (no `--load-sa` concept exists in Hammerspoon) | high (by construction) |
| Since yabai 7.1.25 (2026-05) moving windows between Spaces works **with SIP enabled** via `SLSPerformAsynchronousBridgedWindowManagementOperation` + private `SLSBridgedMoveWindowsToManagedSpaceOperation` (`initWithWindows:spaceID:`) | commit `3002fcf` — https://github.com/asmvik/yabai/commit/3002fcfe9dd50cb050ff50fc09f83edfa1dcf0ab ; issue #2788 — https://github.com/asmvik/yabai/issues/2788 | high (code + maintainer confirmation in #205) |
| `window --space` does **not** switch the current Space; it moves the window and leaves you where you are. (`--space N --focus` additionally switches.) | yabai `src/message.c:2150-2158` → `window_manager_send_window_to_space` (`src/window_manager.c:2098-2128`), which never calls `space_manager_focus_space`; wiki Commands.md:278-291 — https://github.com/asmvik/yabai/blob/477e859d26dd4489095c55057692abfe809e7502/src/message.c#L2150-L2158 | high |
| The bridged op **fails silently** on macOS 27.3 beta 2: `window --space` exits 0, WindowManager logs `Rejecting bridged window management operation SLSBridgedMoveWindowsToManagedSpaceOperation`, `SLSMoveWindowsToManagedSpace` returned error 3 | yabai issue #2853 (open, 2026-11-17) — https://github.com/asmvik/yabai/issues/2853 | medium (single high-quality report with system log) |
| Moving to an **empty** destination Space silently does nothing on 26.4.1 (works if the destination has ≥1 window) | yabai issue #2789 (open) — https://github.com/asmvik/yabai/issues/2789 | medium (single report) |
| On Sequoia, moving windows to other Spaces *required* SIP partially disabled + scripting addition (before the 7.1.25 bridged-op work) | yabai issue #2380, maintainer comment — https://github.com/asmvik/yabai/issues/2380#issuecomment-2271307401 | high (maintainer statement) |

### 1.5 Individual private symbols

| symbol | where it is called from | can an ordinary SIP-on process use it on another app's window on another Space? | source |
|---|---|---|---|
| `SLSCopySpacesForWindows` | yabai daemon, Hammerspoon, AltTab | **yes, read-only** — this is how every project maps wid→Space across all Spaces | yabai `src/window.c:67-87`, Hammerspoon `libspaces.m:225`, AltTab `SkyLight.framework.swift:84-85` — high |
| `SLSCopyWindowsWithOptionsAndTags` | yabai daemon (`src/space.c:25`), AltTab (`CGSCopyWindowsWithOptionsAndTags`) | **yes, read-only** — returns z-ordered wids for any Space, no SA | high |
| `SLSGetWindowBounds` | yabai daemon (`src/window.c:204`) | **yes, read-only** — this is how yabai fills `frame` for windows it has no AX ref for (see issue #2480's JSON with real frame + empty role) | high |
| `SLSMoveWindowsToManagedSpace` | yabai daemon, Hammerspoon | historically yes; broken since 14.5; `void` so failures are invisible; error 3 on 27.3 beta | high (code) / medium (#2853) |
| `SLSSpaceSetCompatID` + `SLSSetWindowListWorkspace` | yabai daemon (fallback), Hammerspoon | **yes** — Hammerspoon ships this as `hs.spaces.moveWindowToSpace` with no SIP changes | high |
| `SLSBridgedMoveWindowsToManagedSpaceOperation` (+ `SLSPerformAsynchronousBridgedWindowManagementOperation`) | yabai daemon | **yes on ≤26.4.1** per #2788; **rejected on 27.3 beta 2** per #2853 | medium-high |
| `SLSOrderWindow` | yabai: own feedback windows from the daemon (`src/view.c:42,114`); other apps' windows only inside the Dock-injected SA payload (`payload.m:868`); `window --raise/--lower` documented as SIP-required (`doc/yabai.1:662-673`) | no evidence of a non-SA cross-app use | high (negative evidence by construction) |
| `SLSSetWindowTags` / `SLSClearWindowTags` | yabai SA payload only (sticky tag `1<<11`, shadow `1<<3`); `window --toggle sticky/shadow` documented SIP-required (`doc/yabai.1:955-959`) | no evidence of non-SA use | high |
| `SLSSetWindowTransform` | yabai SA payload only (`payload.m:595-630`, `do_window_scale`), reached via `scripting_addition_scale_window` (`src/window_manager.c:2435`) | no evidence of non-SA use | high (negative) |
| `CGSSetWindowTransform` | **appears nowhere in yabai, AeroSpace, Hammerspoon or AltTab** | UNVERIFIED — do not assume it exists on 26/27 | high (absence in 4 codebases) |
| `SLSMoveWindowWithGroup` + `SLSReassociateWindowsSpacesByGeometry` | yabai SA payload only (`payload.m:632-648`, mouse-drag path; daemon falls back to AX when `sa_payload_send` returns false) | no evidence of non-SA use | high (negative) |
| `SLSMoveWindow` | **declared at `src/misc/extern.h:65`, zero call sites anywhere in `src/`** (not commented out, simply unused) | UNVERIFIED — yabai never calls it | high (absence) |

### 1.6 AeroSpace: avoids the problem instead of solving it

| claim | source | confidence |
|---|---|---|
| `move-node-to-workspace` is a pure in-memory tree rebind: `window.bind(to: targetContainer, ...)`; no AX write and no macOS Space change | `Sources/AppBundle/command/impl/MoveNodeToWorkspaceCommand.swift:31-45` — https://github.com/nikitabobko/AeroSpace/blob/d69a64d833ca2cfe0e088cfae8e5e9751ec9eff3/Sources/AppBundle/command/impl/MoveNodeToWorkspaceCommand.swift#L31-L45 | high |
| AeroSpace "workspaces" are virtual; inactive ones are hidden by parking their windows in a screen corner with AX frame writes, all on the **same** macOS Space | `docs/guide.adoc:428-456` — https://github.com/nikitabobko/AeroSpace/blob/d69a64d833ca2cfe0e088cfae8e5e9751ec9eff3/docs/guide.adoc#L428-L456 ; `Sources/AppBundle/tree/MacWindow.swift:139-171` | high |
| Only each monitor's **visible** workspace is laid out; hidden workspaces receive no frame writes | `Sources/AppBundle/layout/layoutRecursive.swift:22, 40-50` | high |
| Native-fullscreen windows (which live on their own Space) are moved to a container and explicitly not laid out ("Nothing to do for weirdos") | `layoutRecursive.swift:61-63`, `normalizeLayoutReason.swift:35-37` | high |
| AeroSpace's only private API on master is `_AXUIElementGetWindow`; no SkyLight calls, no CGS calls | `Sources/PrivateApi/include/private.h:26` — https://github.com/nikitabobko/AeroSpace/blob/d69a64d833ca2cfe0e088cfae8e5e9751ec9eff3/Sources/PrivateApi/include/private.h#L26 | high |
| A proposed (unmerged) PR adds `_SLPSSetFrontProcessWithOptions` + `SLPSPostEventRecordTo` for cross-monitor focus, mirroring yabai/Amethyst | AeroSpace PR #2179 — https://github.com/nikitabobko/AeroSpace/pull/2179 | high (as a proposal, not shipped) |
| Guide states Apple gives no public API to move windows between Spaces, and recommends using a single macOS Space | `docs/guide.adoc:431-447` | high |

### 1.7 AltTab (WindowServer-first architecture)

| claim | source | confidence |
|---|---|---|
| The AX↔wid bridge is one-directional; off-Space elements are acquired by enumerate-and-match and cached | `src/windowserver/README.md:34-46` — https://github.com/lwouis/alt-tab-macos/blob/950c1a4e749aef53637bf2833b4a09328cdbce8e/src/windowserver/README.md#L34-L46 | high |
| Every AX notification carries the element of the window it is about, and AppKit's posting path does not consult Space — so a window `AXWindows` hides still hands over its element when announced | same, `:48-53` | medium-high (their measurement) |
| `CGSHWCaptureWindowList` captures windows in other Spaces (WindowServer can see them) | `src/macos/api-wrappers/SkyLight.framework.swift:27-35` | high (comment + shipped use) |
| SLS window-query bounds use the same top-left-origin coordinates as `kAXPosition`/`kCGWindowBounds`, "verified equal to both on macOS 26" | `SkyLight.framework.swift:223-239` | high |
| These private calls were exercised on macOS 27.0.1 (query options, notification ids 804/1325/1326) | `SkyLight.framework.swift:141-153`, `:179-182` | high |

---

## 2. Key code snippets

**yabai never flushes frames for a non-visible Space** (`src/view.c:850-858`):

```c
void view_flush(struct view *view)
{
    if (space_is_visible(view->sid)) {
        window_node_flush(view->root);
        view_clear_flag(view, VIEW_IS_DIRTY);
    } else {
        view_set_flag(view, VIEW_IS_DIRTY);
    }
}
```

**An AX frame write, return value discarded** (`src/window_manager.c:417-425`):

```c
void window_manager_move_window(struct window *window, float x, float y)
{
    CGPoint position = CGPointMake(x, y);
    CFTypeRef position_ref = AXValueCreate(kAXValueTypeCGPoint, (void *)&position);
    if (!position_ref) return;
    AXUIElementSetAttributeValue(window->ref, kAXPositionAttribute, position_ref);
    CFRelease(position_ref);
}
```

**`window --space` needs no current-Space change** (`src/message.c:2150-2158`):

```c
} else if (token_equals(command, COMMAND_WINDOW_SPACE)) {
    struct selector selector = parse_space_selector(rsp, &message, space_manager_active_space(), false);
    if (selector.did_parse && selector.sid) {
        if (space_is_fullscreen(selector.sid)) { ... }
        else window_manager_send_window_to_space(&g_space_manager, &g_window_manager,
                                                 acting_window, selector.sid, false);
    }
}
```

**bridged move, then `SLSSpaceSetFrontPSN`, then tile (deferred if invisible)** (`src/window_manager.c:2121-2127`):

```c
space_manager_move_window_to_space(dst_sid, window);
SLSSpaceSetFrontPSN(g_connection, dst_sid, window->application->psn);

if (window_manager_should_manage_window(window)) {
    struct view *view = space_manager_tile_window_on_space(sm, window, dst_sid);
    window_manager_add_managed_window(wm, window, view);
}
```

**the SIP-on move path** (`src/space_manager.c:688-695`):

```c
if (SLSPerformAsynchronousBridgedWindowManagementOperation) {
    CFArrayRef window_list_ref = cfarray_of_cfnumbers(&window->id, sizeof(uint32_t), 1, kCFNumberSInt32Type);
    Class cls = objc_getClass("SLSBridgedMoveWindowsToManagedSpaceOperation");
    SEL sel = sel_registerName("initWithWindows:spaceID:");
    id operation = ((id (*)(id, SEL, id, uint64_t))objc_msgSend)([cls alloc], sel, (__bridge id)window_list_ref, sid);
    SLSPerformAsynchronousBridgedWindowManagementOperation(operation);
```

**Hammerspoon's compat-ID move** (`extensions/spaces/libspaces.m:183-190`):

```c
// https://github.com/koekeishiya/yabai/commit/98bbdbd1363f27d35f09338cded0de1ec010d830
if (workspace_is_macos_sonoma14_5_or_newer()) {
    SLSSpaceSetCompatID(g_connection, sid, 0x79616265);
    SLSSetWindowListWorkspace(g_connection, &wid, 1, 0x79616265);
    SLSSpaceSetCompatID(g_connection, sid, 0x0);
} else {
    SLSMoveWindowsToManagedSpace(g_connection, (__bridge CFArrayRef)windows, sid) ;
}
```

**brute-forced AX element** (`src/window_manager.c:1673-1690`):

```c
CFMutableDataRef data_ref = CFDataCreateMutable(NULL, 0x14);
CFDataIncreaseLength(data_ref, 0x14);
uint8_t *data = CFDataGetMutableBytePtr(data_ref);
*(uint32_t *) (data + 0x0) = application->pid;
*(uint32_t *) (data + 0x8) = 0x636f636f;
for (uint64_t element_id = 0; element_id < 0x7fff; ++element_id) {
    memcpy(data+0xc, &element_id, sizeof(uint64_t));
    AXUIElementRef element_ref = _AXUIElementCreateWithRemoteToken(data_ref);
```

**AeroSpace's `move-node-to-workspace`** (no Space involved):

```swift
window.bind(to: targetContainer, adaptiveWeight: WEIGHT_AUTO, index: index)
return .from(bool: focusFollowsWindow ? window.focusWindow() : true)
```

---

## 3. What the sources imply for our experiment matrix

### Already known to work (do not spend experiment budget proving them)

| technique | why it works | read/write |
|---|---|---|
| `SLSCopySpacesForWindows(cid, 0x7, [wid])` | used by yabai, Hammerspoon and AltTab; pure WindowServer read | R |
| `SLSCopyWindowsWithOptionsAndTags(cid, owner, [sid], options, …)` | used by yabai/AltTab to enumerate any Space (including non-visible) | R |
| `SLSGetWindowBounds(cid, wid, &rect)` | yabai's own `query --windows.frame` path; works for windows with no AX ref (issue #2480 output shows a real frame with empty `role`/`subrole`) | R |
| `_AXUIElementCreateWithRemoteToken` brute force | two independent shipping implementations (yabai, AltTab); daemon-side, SIP-on | obtain element |
| `SLSSpaceSetCompatID` + `SLSSetWindowListWorkspace` | Hammerspoon ships it for another app's window with no SIP change | W (cross-Space move) |
| bridged `SLSBridgedMoveWindowsToManagedSpaceOperation` | yabai 7.1.25; works SIP-on on ≤26.4.1 | W (cross-Space move) |

### Known no-ops / known-broken (and why)

| technique | status | why |
|---|---|---|
| `AXWindows` enumeration for off-Space windows | returns nothing | documented by all three AX-based projects |
| `AXPosition`/`AXSize` write on an off-Space window | **treat as unreliable**, not proven impossible | yabai never even attempts it (`view_flush` gate) and its pre-7.1.7 docs said commands "will NOT WORK"; AeroSpace refuses cross-Space frame writes by design; no source proves it silently succeeds either |
| trusting `AXUIElementSetAttributeValue`'s return value | false positive | yabai and Hammerspoon discard it; issue #2836 shows exit 0 + no movement even on a visible window (stale element) |
| trusting `window --space` exit code | false positive | the SLS move is `void`/async; #2853 (27.3 beta rejects bridged op, exit 0) and #2789 (empty destination, "no visible error") |
| `SLSMoveWindowsToManagedSpace` alone | broken since 14.5 | both projects replaced it with the compat-ID trick |
| `SLSSetWindowTags`, `SLSOrderWindow` (cross-app), `SLSSetWindowTransform`, `SLSMoveWindowWithGroup`, `SLSReassociateWindowsSpacesByGeometry` | only ever called from yabai's Dock-injected scripting addition | yabai routes them through `sa_payload_send`, which returns false when no SA socket exists; no shipping project calls them SIP-on |
| `SLSMoveWindow` | never called by anyone we read | declared but dead in yabai; no evidence it does anything on 26/27 |
| `CGSSetWindowTransform` | not present in any of the four codebases | do not plan around it |

### Unknown — these are the real experiments

1. **Does `AXUIElementSetAttributeValue(kAXPosition/kAXSize)` on a brute-forced off-Space element report success, and is it applied now, on Space activation, or never?** No primary source answers this. Readback must be `SLSGetWindowBounds` / `CGWindowListCopyWindowInfo`, never the AX element.
2. **Does a cached element obtained while the window was current remain writable after switching away?** AltTab proves cached elements remain *identifiable* (`_AXUIElementGetWindow`) and *queryable* for key/main; it never writes frames. yabai keeps the element and only writes when the Space returns.
3. **Which macOS 27 builds still accept the bridged move?** Only 26.4.1 (works) and 27.3 beta 2 (rejected) are evidenced. 27.0/27.1/27.2 are untested in public sources.
4. **Does the compat-ID path still work on macOS 27?** Hammerspoon's `workspace_is_macos_sonoma14_5_or_newer()` sends every newer OS down it, but there is no 27-specific report either way.
5. **`CGWindowListCopyWindowInfo(.optionAll)` cross-Space inclusion** — never directly stated; Hammerspoon's list uses `.optionOnScreenOnly`, and yabai/AltTab read frames through SLS instead.

### Suggested matrix (off-Space window, SIP-on)

| # | read path | write path | verified by | expected |
|---|---|---|---|---|
| 1 | `SLSGetWindowBounds` | none | SLS readback | baseline: frame readable off-Space |
| 2 | brute-forced AX element | `AXPosition`/`AXSize` | `SLSGetWindowBounds` + fresh AX read | *the* unknown; expect success-code-with-no-effect or deferred effect |
| 3 | cached AX element from when current | `AXPosition`/`AXSize` after switching away | SLS readback | unknown; check whether element goes stale (`kAXErrorInvalidUIElement` vs silent) |
| 4 | any | bridged `SLSBridgedMoveWindowsToManagedSpaceOperation` | `window_space(wid)` via `SLSCopySpacesForWindows` | move to another Space, no focus change |
| 5 | any | compat-ID `SLSSpaceSetCompatID`+`SLSSetWindowListWorkspace` | same | fallback if #4 rejected |
| 6 | any | `SLSMoveWindowsToManagedSpace` | same | likely no-op on 26/27; `void`, so no error to observe |

For every write, the acceptance test must be a WindowServer read (`SLSGetWindowBounds` / `SLSCopySpacesForWindows`),
never the AX element and never the command's exit status — this matches the project's existing
"WindowServer vs AX" restore lesson.

---

## 4. Explicitly unverified

- **UNVERIFIED:** any direct measurement of AX position/size writes on a window known to be on a
  non-current Space. The claim "AX writes are dropped when the window is off-Space" is *inferred* from
  (a) yabai's deliberate deferral, (b) yabai's old documentation, (c) AeroSpace's design. It is not
  demonstrated by a primary source.
- **UNVERIFIED:** `SLSMoveWindow` behaviour — zero call sites found in yabai, Hammerspoon, AeroSpace, AltTab.
- **UNVERIFIED:** `CGSSetWindowTransform` on macOS 26/27 — no usage found anywhere.
- **UNVERIFIED:** `SLSSetWindowTransform` on another app's window without a scripting addition.
- **UNVERIFIED:** whether `SLSOrderWindow`, `SLSSetWindowTags` are *hard-blocked* for non-SA processes or
  merely never attempted; yabai's code only proves it never attempts them outside the SA.
- **UNVERIFIED:** macOS 27.0/27.1/27.2 behaviour of the bridged move (only 26.4.1 and 27.3 beta 2 are evidenced).
- **UNVERIFIED:** Apple has any *documented* statement that `kAXWindowsAttribute` is Space-scoped; the
  behaviour is documented only by third-party projects.
- **PARTIAL:** the `_AXUIElementCreateWithRemoteToken` token layout has two implementations but only one
  origin (decodism); yabai's field order (`pid @0`, `0x636f636f @8`, id `@0xc`) matches decodism's Swift.
- Issue reports (#2789, #2833, #2836, #2853) are individual user reports. They are detailed and internally
  consistent, but are not maintainer-confirmed measurements.

---

## 5. Sources fetched

Code (pinned):
- yabai: https://github.com/asmvik/yabai/blob/477e859d26dd4489095c55057692abfe809e7502/src/space_manager.c#L665-L705
- yabai extern.h: https://github.com/asmvik/yabai/blob/477e859d26dd4489095c55057692abfe809e7502/src/misc/extern.h#L55-L97
- yabai payload.m: https://github.com/asmvik/yabai/blob/477e859d26dd4489095c55057692abfe809e7502/src/osax/payload.m#L44-L67
- yabai view.c: https://github.com/asmvik/yabai/blob/477e859d26dd4489095c55057692abfe809e7502/src/view.c#L850-L858
- yabai window_manager.c: https://github.com/asmvik/yabai/blob/477e859d26dd4489095c55057692abfe809e7502/src/window_manager.c#L1662-L1725
- yabai window.c: https://github.com/asmvik/yabai/blob/477e859d26dd4489095c55057692abfe809e7502/src/window.c#L198-L208
- yabai docs: https://github.com/asmvik/yabai/blob/477e859d26dd4489095c55057692abfe809e7502/doc/yabai.asciidoc#L585-L593
- yabai CHANGELOG: https://github.com/asmvik/yabai/blob/477e859d26dd4489095c55057692abfe809e7502/CHANGELOG.md#L18-L20
- AeroSpace accessibility.swift: https://github.com/nikitabobko/AeroSpace/blob/d69a64d833ca2cfe0e088cfae8e5e9751ec9eff3/Sources/AppBundle/util/accessibility.swift#L272-L277
- AeroSpace MacApp.swift: https://github.com/nikitabobko/AeroSpace/blob/d69a64d833ca2cfe0e088cfae8e5e9751ec9eff3/Sources/AppBundle/tree/MacApp.swift#L339-L382
- AeroSpace MoveNodeToWorkspaceCommand.swift: https://github.com/nikitabobko/AeroSpace/blob/d69a64d833ca2cfe0e088cfae8e5e9751ec9eff3/Sources/AppBundle/command/impl/MoveNodeToWorkspaceCommand.swift#L31-L45
- AeroSpace guide: https://github.com/nikitabobko/AeroSpace/blob/d69a64d833ca2cfe0e088cfae8e5e9751ec9eff3/docs/guide.adoc#L428-L456
- Hammerspoon libspaces.m: https://github.com/Hammerspoon/hammerspoon/blob/f3928953b584a91ed74d0402ddd6dfb2f9b97629/extensions/spaces/libspaces.m#L142-L200
- Hammerspoon HSuicore.m: https://github.com/Hammerspoon/hammerspoon/blob/f3928953b584a91ed74d0402ddd6dfb2f9b97629/Hammerspoon/HSuicore.m#L748-L781
- Hammerspoon window.lua: https://github.com/Hammerspoon/hammerspoon/blob/f3928953b584a91ed74d0402ddd6dfb2f9b97629/extensions/window/window.lua#L54-L83
- AltTab SkyLight.framework.swift: https://github.com/lwouis/alt-tab-macos/blob/950c1a4e749aef53637bf2833b4a09328cdbce8e/src/macos/api-wrappers/SkyLight.framework.swift#L20-L242
- AltTab windowserver/README.md: https://github.com/lwouis/alt-tab-macos/blob/950c1a4e749aef53637bf2833b4a09328cdbce8e/src/windowserver/README.md#L34-L53
- AltTab WindowElementAcquisition.swift: https://github.com/lwouis/alt-tab-macos/blob/950c1a4e749aef53637bf2833b4a09328cdbce8e/src/windowserver/WindowElementAcquisition.swift#L1-L13

Commits / issues / discussions:
- yabai commit `3002fcf` (SIP-enabled move): https://github.com/asmvik/yabai/commit/3002fcfe9dd50cb050ff50fc09f83edfa1dcf0ab
- yabai commit `15995ae` (AX-ref brute force): https://github.com/asmvik/yabai/commit/15995ae1429852bfa37b356f27da8a06d0337df5
- yabai #2788: https://github.com/asmvik/yabai/issues/2788
- yabai #2789 (empty destination Space): https://github.com/asmvik/yabai/issues/2789
- yabai #2853 (macOS 27.3 beta rejects bridged move): https://github.com/asmvik/yabai/issues/2853
- yabai #2836 (stale AX element, success without effect): https://github.com/asmvik/yabai/issues/2836
- yabai #2833 (inactive-space launch, never tracked): https://github.com/asmvik/yabai/issues/2833
- yabai #2480 (off-Space query: real frame, empty role): https://github.com/asmvik/yabai/issues/2480
- yabai #2380 + maintainer comment (Sequoia needed SA): https://github.com/asmvik/yabai/issues/2380#issuecomment-2271307401
- yabai #205 comment (SIP-on move confirmed): https://github.com/asmvik/yabai/issues/205#issuecomment-4408847755
- yabai #205 comment (focusing a window on another Space switches Space, SIP-on, 2019): https://github.com/asmvik/yabai/issues/205#issuecomment-520012620
- alt-tab-macos #1324 comment (remote-token brute force): https://github.com/lwouis/alt-tab-macos/issues/1324#issuecomment-2631035482
- AeroSpace #545 (maintainer: wants zero AX calls to invisible-workspace windows): https://github.com/nikitabobko/AeroSpace/issues/545
- AeroSpace PR #2179 (proposed SkyLight focus path): https://github.com/nikitabobko/AeroSpace/pull/2179
- Rectangle #137 (no public Spaces API): https://github.com/rxhanson/Rectangle/issues/137

Note on reachability: `grep.app` was blocked by a Vercel bot checkpoint, so no cross-repo code search
was possible; all code claims above come from cloned repositories, not from search-engine snippets.

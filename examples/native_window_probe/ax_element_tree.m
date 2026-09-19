// Read-only diagnostic: an application's Accessibility element tree.
//
// Answers "what is inside this window, and which of those elements survive a
// native tab switch or a new tab?" — the tree half that `ax_window_facts.m`
// deliberately leaves out (it inspects elements, never their children).
//
// `CFHash(element)` is printed for every node. It is stable for one element
// across reads and changes when the application rebuilds that element, which is
// how the retention facts in the research note below were measured. Hash values
// are diagnostic display only in this probe; Spool itself does use hashes as
// identity evidence: `WindowApi::retained_identity` is the retained chrome
// anchor's `CFHash` for replacement decisions, while `WindowIncarnation` stays
// the surface element's hash — a generation marker, never window identity (see
// ADR 0012).
//
// Build and run:
//
//   clang -fobjc-arc -Wall -Wextra -framework Cocoa -framework ApplicationServices \
//         -o /tmp/ax_element_tree examples/native_window_probe/ax_element_tree.m
//
//   /tmp/ax_element_tree pid:836 4 children   # whole application tree (default)
//   /tmp/ax_element_tree com.apple.finder 1 windows
//   /tmp/ax_element_tree pid:836 3 window     # first AXWindows entry, 3 levels
//   /tmp/ax_element_tree pid:836 0 anchor
//   /tmp/ax_element_tree pid:836 120 hold    # retain the anchor, wait for a change
//   /tmp/ax_element_tree com.apple.finder 900 watch
//   /tmp/ax_element_tree pid:820 32767 brute 65684 65680   # ids AXWindows omits
//   /tmp/ax_element_tree pid:820 32767 survey  # counts only: cold passes show with_wid=0
//   /tmp/ax_element_tree pid:836 6 ancestors 87 # walk AXParent from an element
//   /tmp/ax_element_tree pid:836 0 ident       # window / tab group / tab hashes
//   /tmp/ax_element_tree pid:836 0 attrs       # every advertised attribute of
//                                              # window / tab group / first tab
//
// Modes:
//   children  walk the application element (default)
//   windows   one line per `AXWindows` entry, including entries that are not
//             windows at all (Finder publishes its desktop `AXScrollArea` there
//             with window number 0)
//   window    walk the first `AXWindows` entry
//   anchor    resolve every direct `AXTabGroup`'s `AXWindow` owner and compare it
//             with the published window — the same resolution
//             `WindowApi::represented_window_id` performs
//   hold      resolve the anchor, keep that element handle, wait for the
//             published window to change (the argument is a duration here), then
//             ask the retained handle where it points. This is the question the
//             retained-chrome design rests on: a handle taken before a native
//             change must still resolve afterwards, or reconciliation would
//             have to re-enumerate the window's children.
//   watch     print one line per observed change of the window's structure: the
//             published surface, the current anchor and its resolution, the tab
//             count and selection, the anchor captured at the first observation
//             (kept for the whole run), and the process's surfaces. Watch it
//             while performing native actions (switch or close tabs, enter
//             fullscreen, change Space, quit the application) instead of trying
//             to time a read against an action. Tab titles are deliberately not
//             printed: a terminal application puts content in them. The argument
//             is a duration. A bundle-id target is re-resolved across an
//             application restart; a `pid:` target is not.
//   brute     reconstruct elements from the remote token (pid + `coco` +
//             element_id) for element ids below the argument, printing every one
//             whose containing window is in the id list. This is the workaround
//             yabai uses for windows on inactive spaces and the order Spool's
//             discovery uses (wid before role). `_AXUIElementGetWindow` answers
//             for any element, so one window matches several elements with
//             different roles: role is what separates them.
//
// Background: docs/research/native-tab-platform-observation-2026-09-11.md

#import <ApplicationServices/ApplicationServices.h>
#import <Cocoa/Cocoa.h>

extern AXError _AXUIElementGetWindow(AXUIElementRef element, CGWindowID *window_id);
extern AXUIElementRef _AXUIElementCreateWithRemoteToken(CFDataRef token);

/// Stop a runaway walk over an application with a huge element tree.
static const int kNodeBudget = 400;

static int g_nodes;

/// One attribute as display text. AX elements and element arrays collapse to
/// `<element>`, so only values are printed and never a recursive description.
static NSString *attribute_text(AXUIElementRef element, CFStringRef name, NSUInteger limit) {
    CFTypeRef value = NULL;
    if (AXUIElementCopyAttributeValue(element, name, &value) != kAXErrorSuccess || !value) {
        return nil;
    }
    CFTypeID type = CFGetTypeID(value);
    NSString *text = nil;
    if (type == AXUIElementGetTypeID()) {
        text = @"<element>";
    } else if (type == CFArrayGetTypeID()) {
        CFArrayRef array = (CFArrayRef)value;
        NSMutableArray<NSString *> *items = [NSMutableArray array];
        for (CFIndex i = 0; i < CFArrayGetCount(array); i++) {
            CFTypeRef item = CFArrayGetValueAtIndex(array, i);
            if (CFGetTypeID(item) == AXUIElementGetTypeID()) {
                [items addObject:@"<element>"];
                continue;
            }
            [items addObject:[(__bridge id)item description] ?: @"?"];
        }
        text = [items componentsJoinedByString:@"|"];
    } else if (type == AXValueGetTypeID()) {
        // Geometry reads as `(x,y)` / `(WxH)` instead of an opaque AXValue.
        AXValueRef ax_value = (AXValueRef)value;
        AXValueType value_type = AXValueGetType(ax_value);
        if (value_type == kAXValueCGPointType) {
            CGPoint point = CGPointZero;
            if (AXValueGetValue(ax_value, value_type, &point)) {
                text = [NSString stringWithFormat:@"(%.0f,%.0f)", point.x, point.y];
            }
        } else if (value_type == kAXValueCGSizeType) {
            CGSize size = CGSizeZero;
            if (AXValueGetValue(ax_value, value_type, &size)) {
                text = [NSString stringWithFormat:@"(%.0fx%.0f)", size.width, size.height];
            }
        }
        if (text == nil) {
            text = [(__bridge id)value description];
        }
    } else {
        text = [(__bridge id)value description];
    }
    CFRelease(value);
    if (text.length > limit) {
        text = [[text substringToIndex:limit] stringByAppendingString:@"…"];
    }
    return [text stringByReplacingOccurrencesOfString:@"\n" withString:@" "];
}

/// This element's `AXChildren` entries that are themselves elements. An
/// unreadable or absent attribute is an empty list, matching how the production
/// reader treats a failing enumeration.
static NSArray *element_children(AXUIElementRef element) {
    CFTypeRef value = NULL;
    if (AXUIElementCopyAttributeValue(element, kAXChildrenAttribute, &value) != kAXErrorSuccess ||
        !value) {
        return @[];
    }
    NSMutableArray *children = [NSMutableArray array];
    if (CFGetTypeID(value) == CFArrayGetTypeID()) {
        CFArrayRef array = (CFArrayRef)value;
        for (CFIndex i = 0; i < CFArrayGetCount(array); i++) {
            CFTypeRef item = CFArrayGetValueAtIndex(array, i);
            if (CFGetTypeID(item) == AXUIElementGetTypeID()) {
                [children addObject:(__bridge id)item];
            }
        }
    }
    CFRelease(value);
    return children;
}

static CGWindowID element_window_id(AXUIElementRef element) {
    CGWindowID window_id = 0;
    _AXUIElementGetWindow(element, &window_id);
    return window_id;
}

static NSString *element_line(AXUIElementRef element, int depth) {
    NSMutableString *line = [NSMutableString string];
    for (int i = 0; i < depth; i++) {
        [line appendString:@"  "];
    }
    NSString *role = attribute_text(element, kAXRoleAttribute, 40);
    NSString *subrole = attribute_text(element, kAXSubroleAttribute, 40);
    [line appendFormat:@"%@%@", role ?: @"?",
                       subrole.length > 0 ? [@"/" stringByAppendingString:subrole] : @""];
    CGWindowID window_id = element_window_id(element);
    if (window_id != 0) {
        [line appendFormat:@"  wid=%u", (unsigned)window_id];
    }
    [line appendFormat:@"  hash=%lu", (unsigned long)CFHash(element)];
    for (NSString *name in @[ @"AXPosition", @"AXSize", @"AXTitle", @"AXDescription", @"AXValue",
                              @"AXIdentifier", @"AXRoleDescription", @"AXMinimized", @"AXFocused",
                              @"AXMain", @"AXFullScreen" ]) {
        NSString *text = attribute_text(element, (__bridge CFStringRef)name, 48);
        if (text.length > 0) {
            [line appendFormat:@"  %@=%@", [name substringFromIndex:2], text];
        }
    }
    return line;
}

static void dump_element(AXUIElementRef element, int depth, int max_depth) {
    if (depth > max_depth || g_nodes >= kNodeBudget) {
        return;
    }
    g_nodes++;
    printf("%s\n", element_line(element, depth).UTF8String);
    for (id child in element_children(element)) {
        dump_element((__bridge AXUIElementRef)child, depth + 1, max_depth);
    }
}

/// The `AXWindows` attribute, or nil when the application cannot answer.
static CFArrayRef copy_windows(AXUIElementRef application) {
    CFTypeRef value = NULL;
    if (AXUIElementCopyAttributeValue(application, kAXWindowsAttribute, &value) != kAXErrorSuccess ||
        !value) {
        return NULL;
    }
    if (CFGetTypeID(value) != CFArrayGetTypeID()) {
        CFRelease(value);
        return NULL;
    }
    return (CFArrayRef)value;
}

static void list_windows(AXUIElementRef application) {
    CFArrayRef windows = copy_windows(application);
    if (windows == NULL) {
        printf("AXWindows unavailable\n");
        return;
    }
    for (CFIndex i = 0; i < CFArrayGetCount(windows); i++) {
        CFTypeRef item = CFArrayGetValueAtIndex(windows, i);
        if (CFGetTypeID(item) != AXUIElementGetTypeID()) {
            continue;
        }
        AXUIElementRef window = (AXUIElementRef)item;
        printf("[%ld] role=%s subrole=%s wid=%u hash=%lu title=%s\n", (long)i,
               [attribute_text(window, kAXRoleAttribute, 40) UTF8String] ?: "?",
               [attribute_text(window, kAXSubroleAttribute, 40) UTF8String] ?: "-",
               (unsigned)element_window_id(window), (unsigned long)CFHash(window),
               [attribute_text(window, kAXTitleAttribute, 40) UTF8String] ?: "");
    }
    CFRelease(windows);
}

/// The resolution `WindowApi::represented_window_id` performs: every direct
/// `AXTabGroup` child, and the window its `AXWindow` attribute points at.
/// `AXWindows[0]` is not necessarily the window: Finder publishes its desktop
/// `AXScrollArea` and transient panels there too, and a 14pt tooltip can sort
/// first. Prefer the first entry that is an `AXWindow`; -1 when there is none.
static CFIndex published_window_index(CFArrayRef windows) {
    for (CFIndex i = 0; i < CFArrayGetCount(windows); i++) {
        CFTypeRef item = CFArrayGetValueAtIndex(windows, i);
        if (CFGetTypeID(item) != AXUIElementGetTypeID()) {
            continue;
        }
        NSString *role = attribute_text((AXUIElementRef)item, kAXRoleAttribute, 40);
        if ([role isEqualToString:@"AXWindow"]) {
            return i;
        }
    }
    return CFArrayGetCount(windows) > 0 ? 0 : -1;
}

/// Every direct `AXTabGroup` child, in tree order. More than one is the ambiguity
/// `direct_presentation_anchor` refuses to guess about.
static NSArray *direct_tab_groups(AXUIElementRef window) {
    NSMutableArray *groups = [NSMutableArray array];
    for (id child in element_children(window)) {
        AXUIElementRef element = (__bridge AXUIElementRef)child;
        if ([attribute_text(element, kAXRoleAttribute, 40) isEqualToString:@"AXTabGroup"]) {
            [groups addObject:child];
        }
    }
    return groups;
}

static void print_anchors(AXUIElementRef application) {
    CFArrayRef windows = copy_windows(application);
    if (windows == NULL || CFArrayGetCount(windows) == 0) {
        printf("no published window\n");
        if (windows != NULL) {
            CFRelease(windows);
        }
        return;
    }
    AXUIElementRef window =
        (AXUIElementRef)CFArrayGetValueAtIndex(windows, published_window_index(windows));
    CGWindowID published = element_window_id(window);
    printf("published window: wid=%u hash=%lu role=%s title=%s\n", (unsigned)published,
           (unsigned long)CFHash(window),
           [attribute_text(window, kAXRoleAttribute, 40) UTF8String] ?: "?",
           [attribute_text(window, kAXTitleAttribute, 40) UTF8String] ?: "");
    int anchors = 0;
    for (id child in direct_tab_groups(window)) {
        AXUIElementRef element = (__bridge AXUIElementRef)child;
        anchors++;
        CFTypeRef owner = NULL;
        AXError error = AXUIElementCopyAttributeValue(element, kAXWindowAttribute, &owner);
        CGWindowID owner_id = 0;
        unsigned long owner_hash = 0;
        if (error == kAXErrorSuccess && owner != NULL &&
            CFGetTypeID(owner) == AXUIElementGetTypeID()) {
            owner_id = element_window_id((AXUIElementRef)owner);
            owner_hash = (unsigned long)CFHash((AXUIElementRef)owner);
        }
        printf("anchor AXTabGroup: hash=%lu owner via AXWindow: err=%d wid=%u hash=%lu %s\n",
               (unsigned long)CFHash(element), (int)error, (unsigned)owner_id, owner_hash,
               owner_id == published ? "MATCHES published window" : "DIFFERS");
        if (owner != NULL) {
            CFRelease(owner);
        }
    }
    printf("direct AXTabGroup anchors: %d\n", anchors);
    CFRelease(windows);
}

/// Resolve the anchor now, keep that exact element handle, then wait for the
/// published window to change and ask the retained handle where it points. A
/// handle taken before a native change must still resolve afterwards;
/// re-reading through a fresh window element would only prove that the new
/// chrome exists, which is not the same claim.
///
/// The wait polls for the change instead of trusting wall-clock coordination,
/// because a mis-timed read silently answers the unchanged question.
static void hold_anchor(AXUIElementRef application, int seconds) {
    CFArrayRef windows = copy_windows(application);
    if (windows == NULL || CFArrayGetCount(windows) == 0) {
        printf("no published window\n");
        if (windows != NULL) {
            CFRelease(windows);
        }
        return;
    }
    AXUIElementRef window =
        (AXUIElementRef)CFArrayGetValueAtIndex(windows, published_window_index(windows));
    CGWindowID published = element_window_id(window);
    AXUIElementRef anchor = NULL;
    for (id child in direct_tab_groups(window)) {
        anchor = (AXUIElementRef)CFRetain((CFTypeRef)((__bridge AXUIElementRef)child));
        break;
    }
    printf("published window before: wid=%u hash=%lu\n", (unsigned)published,
           (unsigned long)CFHash(window));
    printf("retained anchor:         hash=%lu role=%s\n",
           (unsigned long)(anchor != NULL ? CFHash(anchor) : 0),
           [attribute_text(anchor, kAXRoleAttribute, 40) UTF8String] ?: "(none)");
    CFRelease(windows);
    if (anchor == NULL) {
        printf("no direct AXTabGroup: nothing to retain\n");
        return;
    }

    printf("waiting up to %d seconds for the published window to change\n", seconds);
    fflush(stdout);
    CGWindowID current = published;
    int waited_ms = 0;
    while (waited_ms < seconds * 1000) {
        usleep(200 * 1000);
        waited_ms += 200;
        CFArrayRef probe = copy_windows(application);
        if (probe == NULL || CFArrayGetCount(probe) == 0) {
            if (probe != NULL) {
                CFRelease(probe);
            }
            continue;
        }
        CGWindowID observed =
            element_window_id((AXUIElementRef)CFArrayGetValueAtIndex(probe, 0));
        CFRelease(probe);
        if (observed != current) {
            printf("published window changed after %dms: %u -> %u\n", waited_ms, (unsigned)current,
                   (unsigned)observed);
            current = observed;
            break;
        }
    }
    if (current == published) {
        printf("no change observed within %d seconds\n", seconds);
    }

    CFTypeRef owner = NULL;
    AXError error = AXUIElementCopyAttributeValue(anchor, kAXWindowAttribute, &owner);
    CGWindowID owner_id = 0;
    if (error == kAXErrorSuccess && owner != NULL &&
        CFGetTypeID(owner) == AXUIElementGetTypeID()) {
        owner_id = element_window_id((AXUIElementRef)owner);
    }
    printf("published window after:  wid=%u\n", (unsigned)current);
    printf("retained anchor after:   hash=%lu role=%s owner via AXWindow: err=%d wid=%u %s\n",
           (unsigned long)CFHash(anchor),
           [attribute_text(anchor, kAXRoleAttribute, 40) UTF8String] ?: "(none)", (int)error,
           (unsigned)owner_id,
           owner_id != 0 && owner_id == current ? "MATCHES new published window"
                                                : "DOES NOT MATCH");
    if (current == published) {
        // A matching read with no change answers the unchanged question; saying
        // so keeps a mistimed run from being quoted as cross-change evidence.
        printf("                         NOTE: no change occurred, so this run does not test "
               "whether a retained handle survives one\n");
    }
    if (owner != NULL) {
        CFRelease(owner);
    }
    CFRelease(anchor);
}

/// The process being watched, and its bundle id when the caller named one, so a
/// restarted application can be re-resolved to its new pid.
static pid_t g_watch_pid;
static NSString *g_watch_bundle;

/// This process's CoreGraphics surfaces as `id@x` plus `*` when the window server
/// flags the surface onscreen. Sorted so a diff between polls is readable.
static NSString *surfaces_summary(pid_t pid) {
    CFArrayRef list = CGWindowListCopyWindowInfo(kCGWindowListOptionAll, kCGNullWindowID);
    NSMutableArray<NSString *> *items = [NSMutableArray array];
    for (NSDictionary *surface in (__bridge NSArray *)list) {
        if ([surface[(id)kCGWindowOwnerPID] intValue] != pid) {
            continue;
        }
        CGRect frame = CGRectZero;
        CGRectMakeWithDictionaryRepresentation(
            (__bridge CFDictionaryRef)surface[(id)kCGWindowBounds], &frame);
        [items addObject:[NSString stringWithFormat:@"%d@%.0f%@",
                                                    [surface[(id)kCGWindowNumber] intValue],
                                                    frame.origin.x,
                                                    [surface[(id)kCGWindowIsOnscreen] boolValue]
                                                        ? @"*"
                                                        : @""]];
    }
    CFRelease(list);
    [items sortUsingSelector:@selector(compare:)];
    return [items componentsJoinedByString:@" "];
}

/// Tab count and selected index. Titles are left out on purpose: a terminal
/// application puts window content in them.
static NSString *tabs_summary(AXUIElementRef tab_group) {
    int count = 0;
    int selected = -1;
    for (id child in element_children(tab_group)) {
        AXUIElementRef element = (__bridge AXUIElementRef)child;
        NSString *role = attribute_text(element, kAXRoleAttribute, 40);
        if (![role isEqualToString:@"AXRadioButton"]) {
            continue;
        }
        if ([[attribute_text(element, kAXValueAttribute, 8) description] isEqualToString:@"1"]) {
            selected = count;
        }
        count++;
    }
    return [NSString stringWithFormat:@"tabs=%d sel=%d", count, selected];
}

/// The anchor's own hash, where its `AXWindow` attribute points, and its tab
/// summary — the three things a native change can move independently.
static NSString *anchor_summary(AXUIElementRef tab_group) {
    NSString *resolution = nil;
    CFTypeRef owner = NULL;
    AXError error = AXUIElementCopyAttributeValue(tab_group, kAXWindowAttribute, &owner);
    if (error == kAXErrorSuccess && owner != NULL &&
        CFGetTypeID(owner) == AXUIElementGetTypeID()) {
        resolution = [NSString stringWithFormat:@"wid=%u h=%lu",
                                               (unsigned)element_window_id((AXUIElementRef)owner),
                                               (unsigned long)CFHash((AXUIElementRef)owner)];
    } else {
        resolution = [NSString stringWithFormat:@"err=%d", (int)error];
    }
    if (owner != NULL) {
        CFRelease(owner);
    }
    return [NSString stringWithFormat:@"anchor h=%lu %@ %@", (unsigned long)CFHash(tab_group),
                                      resolution, tabs_summary(tab_group)];
}

/// One line per observed change of the window's structure.
///
/// Takes ownership of `application`: a bundle-id target is rebuilt from the
/// running application after a restart, so the caller must not release it.
static void watch_structure(AXUIElementRef application, int seconds) {
    printf("# watch: one line per change; `*` = window server flags the surface onscreen\n");
    printf("# HELD is the anchor captured at the first observation and never re-resolved\n");
    fflush(stdout);
    AXUIElementRef held = NULL;
    unsigned long held_hash = 0;
    NSString *last = nil;
    double started = [NSDate timeIntervalSinceReferenceDate];
    while ([NSDate timeIntervalSinceReferenceDate] - started < seconds) {
        NSMutableString *state = [NSMutableString stringWithFormat:@"pid=%d", g_watch_pid];

        CFArrayRef windows = copy_windows(application);
        if (windows == NULL && g_watch_bundle != nil) {
            // The application element is stale when the process restarted.
            NSArray<NSRunningApplication *> *running =
                [NSRunningApplication runningApplicationsWithBundleIdentifier:g_watch_bundle];
            if (running.count > 0 && running.firstObject.processIdentifier != g_watch_pid) {
                g_watch_pid = running.firstObject.processIdentifier;
                CFRelease(application);
                application = AXUIElementCreateApplication(g_watch_pid);
                AXUIElementSetMessagingTimeout(application, 2.0);
                [state appendFormat:@" | application restarted, re-resolved"];
            }
        }
        if (windows != NULL && CFArrayGetCount(windows) > 0) {
            AXUIElementRef window = (AXUIElementRef)CFArrayGetValueAtIndex(
                windows, published_window_index(windows));
            [state appendFormat:@" | published wid=%u h=%lu", (unsigned)element_window_id(window),
                                  (unsigned long)CFHash(window)];
            NSArray *groups = direct_tab_groups(window);
            AXUIElementRef tab_group = NULL;
            if (groups.count > 0) {
                tab_group = (AXUIElementRef)CFRetain((CFTypeRef)((__bridge AXUIElementRef)groups[0]));
            }
            if (tab_group != NULL && held == NULL) {
                held = (AXUIElementRef)CFRetain((CFTypeRef)tab_group);
                AXUIElementSetMessagingTimeout(held, 2.0);
                held_hash = (unsigned long)CFHash(held);
                printf("# holding anchor h=%lu from now on\n", held_hash);
                fflush(stdout);
            }
            [state appendFormat:@" | groups=%lu %@", (unsigned long)groups.count,
                                  tab_group != NULL ? anchor_summary(tab_group)
                                                    : @"anchor (none)"];
            if (tab_group != NULL) {
                CFRelease(tab_group);
            }
        } else {
            [state appendFormat:@" | AXWindows %@", windows == NULL ? @"unreadable" : @"empty"];
        }
        if (held != NULL) {
            CFTypeRef owner = NULL;
            AXError error = AXUIElementCopyAttributeValue(held, kAXWindowAttribute, &owner);
            NSString *resolution = nil;
            if (error == kAXErrorSuccess && owner != NULL &&
                CFGetTypeID(owner) == AXUIElementGetTypeID()) {
                resolution = [NSString stringWithFormat:@"wid=%u",
                                                       (unsigned)element_window_id(
                                                           (AXUIElementRef)owner)];
            } else {
                resolution = [NSString stringWithFormat:@"err=%d", (int)error];
            }
            if (owner != NULL) {
                CFRelease(owner);
            }
            [state appendFormat:@" | HELD h=%lu role=%@ %@", held_hash,
                                  attribute_text(held, kAXRoleAttribute, 40) ?: @"?", resolution];
        }
        [state appendFormat:@" | surfaces %@", surfaces_summary(g_watch_pid)];
        if (![state isEqualToString:last]) {
            printf("T+%6.1fs %s\n", [NSDate timeIntervalSinceReferenceDate] - started,
                   state.UTF8String);
            fflush(stdout);
            last = [state copy];
        }
        if (windows != NULL) {
            CFRelease(windows);
        }
        usleep(500 * 1000);
    }
    if (held != NULL) {
        CFRelease(held);
    }
    CFRelease(application);
}

/// The remote-token trick both yabai and Spool use to address a window the
/// application will not list (its windows are on an inactive Space): build the
/// 20-byte token by hand and let the AX server hand back an element.
///
///   +0x0 pid (4)  +0x4 zero (4)  +0x8 0x636f636f "coco" (4)  +0xc element_id (8)
///
/// Wid is read before role because `_AXUIElementGetWindow` is the cheap local
/// filter and role is a cross-process read; Spool's discovery orders it the same
/// way, yabai reads role first.
static void brute_force_elements(pid_t pid, int limit, NSArray<NSNumber *> *wanted) {
    CFMutableDataRef token = CFDataCreateMutable(NULL, 0x14);
    CFDataIncreaseLength(token, 0x14);
    uint8_t *bytes = CFDataGetMutableBytePtr(token);
    *(uint32_t *)(bytes + 0x0) = (uint32_t)pid;
    *(uint32_t *)(bytes + 0x8) = 0x636f636f;
    NSMutableSet<NSNumber *> *remaining = [NSMutableSet setWithArray:wanted];
    double started = [NSDate timeIntervalSinceReferenceDate];
    int scanned = 0;
    // With no wanted ids the walk lists every element that carries a window.
    for (uint64_t element_id = 0;
         element_id < (uint64_t)limit && (wanted.count == 0 || remaining.count > 0);
         element_id++) {
        memcpy(bytes + 0xc, &element_id, sizeof(uint64_t));
        AXUIElementRef element = _AXUIElementCreateWithRemoteToken(token);
        if (element == NULL) {
            continue;
        }
        scanned++;
        CGWindowID wid = element_window_id(element);
        if (wid != 0 && (wanted.count == 0 || [remaining containsObject:@(wid)])) {
            printf("element_id=%-6llu wid=%-6u hash=%-12lu role=%-14s sub=%-20s value=%-3s id=%-12s title=%s\n",
                   element_id, (unsigned)wid, (unsigned long)CFHash(element),
                   [attribute_text(element, kAXRoleAttribute, 40) UTF8String] ?: "?",
                   [attribute_text(element, kAXSubroleAttribute, 40) UTF8String] ?: "-",
                   [attribute_text(element, kAXValueAttribute, 8) UTF8String] ?: "-",
                   [attribute_text(element, kAXIdentifierAttribute, 20) UTF8String] ?: "-",
                   [attribute_text(element, kAXTitleAttribute, 40) UTF8String] ?: "");
            [remaining removeObject:@(wid)];
        }
        CFRelease(element);
    }
    CFRelease(token);
    printf("scanned=%d elements in %.2fs; unmatched wanted ids: %s\n", scanned,
           [NSDate timeIntervalSinceReferenceDate] - started,
           remaining.count == 0 ? "(none)" : [[remaining.allObjects description] UTF8String]);
}

/// Count what the token walk can see for one pid, without printing every hit:
/// how many elements exist, how many carry a window association, and which
/// window numbers they map to. A pass that creates elements but associates none
/// is the cold-AX shape that makes a full `0x7fff` scan yield nothing.
static void survey_elements(pid_t pid, int limit) {
    CFMutableDataRef token = CFDataCreateMutable(NULL, 0x14);
    CFDataIncreaseLength(token, 0x14);
    uint8_t *bytes = CFDataGetMutableBytePtr(token);
    *(uint32_t *)(bytes + 0x0) = (uint32_t)pid;
    *(uint32_t *)(bytes + 0x8) = 0x636f636f;
    NSMutableDictionary<NSNumber *, NSString *> *windows = [NSMutableDictionary dictionary];
    int created = 0;
    int with_wid = 0;
    double started = [NSDate timeIntervalSinceReferenceDate];
    for (uint64_t element_id = 0; element_id < (uint64_t)limit; element_id++) {
        memcpy(bytes + 0xc, &element_id, sizeof(uint64_t));
        AXUIElementRef element = _AXUIElementCreateWithRemoteToken(token);
        if (element == NULL) {
            continue;
        }
        created++;
        CGWindowID wid = element_window_id(element);
        if (wid != 0) {
            with_wid++;
            if (windows[@(wid)] == nil) {
                windows[@(wid)] = attribute_text(element, kAXRoleAttribute, 40) ?: @"?";
            }
        }
        CFRelease(element);
    }
    CFRelease(token);
    printf("created=%d with_wid=%d  distinct_wids=%lu  (%.2fs)\n", created, with_wid,
           (unsigned long)windows.count, [NSDate timeIntervalSinceReferenceDate] - started);
    for (NSNumber *wid in [windows.allKeys sortedArrayUsingSelector:@selector(compare:)]) {
        printf("   wid=%-6d first_role=%s\n", wid.intValue, windows[wid].UTF8String);
    }
}

/// Every attribute an element advertises, with a short value. This is how a
/// candidate unique identifier is found rather than assumed: `AXIdentifier` is
/// the only id-shaped public attribute the earlier probes happened to read.
static void dump_attributes(AXUIElementRef element, NSString *label) {
    printf("--- %s: role=%s subrole=%s wid=%u hash=%lu\n", label.UTF8String,
           [attribute_text(element, kAXRoleAttribute, 40) UTF8String] ?: "?",
           [attribute_text(element, kAXSubroleAttribute, 40) UTF8String] ?: "-",
           (unsigned)element_window_id(element), (unsigned long)CFHash(element));
    CFArrayRef names = NULL;
    if (AXUIElementCopyAttributeNames(element, &names) != kAXErrorSuccess || names == NULL) {
        printf("    (attribute names unavailable)\n");
        return;
    }
    for (CFIndex i = 0; i < CFArrayGetCount(names); i++) {
        CFStringRef name = CFArrayGetValueAtIndex(names, i);
        if (CFGetTypeID(name) != CFStringGetTypeID()) {
            continue;
        }
        NSString *text = attribute_text(element, name, 60);
        printf("    %-28s = %s\n", [(__bridge NSString *)name UTF8String], text.UTF8String ?: "(no value)");
    }
    CFRelease(names);
}

/// The published window, its direct tab group, and that group's first tab: the
/// three elements whose identity a multi-tab window could be tracked by.
static void audit_window_identity(AXUIElementRef application) {
    CFArrayRef windows = copy_windows(application);
    if (windows == NULL || CFArrayGetCount(windows) == 0) {
        printf("no published window\n");
        if (windows != NULL) {
            CFRelease(windows);
        }
        return;
    }
    AXUIElementRef window =
        (AXUIElementRef)CFArrayGetValueAtIndex(windows, published_window_index(windows));
    CFRetain((CFTypeRef)window);
    CFRelease(windows);
    dump_attributes(window, @"published window");
    NSArray *groups = direct_tab_groups(window);
    if (groups.count == 0) {
        printf("    (no direct AXTabGroup: the window is its own control target)\n");
    }
    for (id group in groups) {
        AXUIElementRef tab_group = (__bridge AXUIElementRef)group;
        dump_attributes(tab_group, @"direct AXTabGroup");
        for (id tab in element_children(tab_group)) {
            AXUIElementRef element = (__bridge AXUIElementRef)tab;
            if ([[attribute_text(element, kAXRoleAttribute, 40) description]
                    isEqualToString:@"AXRadioButton"]) {
                dump_attributes(element, @"first AXTab");
                break;
            }
        }
    }
    CFRelease(window);
}

/// The identity triple a multi-tab window can be tracked by: the published
/// window element, its direct tab group, and each tab. `hash` is
/// `CFHash(element)`, the value Spool already stores as `WindowIncarnation`;
/// `wid` is the surface the element reports belonging to. A trackable identity
/// is one whose hash holds while the wid changes.
static void print_identities(AXUIElementRef application) {
    CFArrayRef windows = copy_windows(application);
    if (windows == NULL || CFArrayGetCount(windows) == 0) {
        printf("ident: no published window\n");
        if (windows != NULL) {
            CFRelease(windows);
        }
        return;
    }
    AXUIElementRef window =
        (AXUIElementRef)CFArrayGetValueAtIndex(windows, published_window_index(windows));
    CFRetain((CFTypeRef)window);
    CFRelease(windows);
    printf("ident: window   hash=%-12lu wid=%-6u role=%s title=%s\n", (unsigned long)CFHash(window),
           (unsigned)element_window_id(window),
           [attribute_text(window, kAXRoleAttribute, 40) UTF8String] ?: "?",
           [attribute_text(window, kAXTitleAttribute, 40) UTF8String] ?: "");
    int index = 0;
    for (id group in direct_tab_groups(window)) {
        AXUIElementRef tab_group = (__bridge AXUIElementRef)group;
        CFRetain((CFTypeRef)tab_group);
        printf("ident: tabgroup hash=%-12lu wid=%-6u desc=%s\n",
               (unsigned long)CFHash(tab_group), (unsigned)element_window_id(tab_group),
               [attribute_text(tab_group, kAXDescriptionAttribute, 40) UTF8String] ?: "");
        for (id tab in element_children(tab_group)) {
            AXUIElementRef element = (__bridge AXUIElementRef)tab;
            NSString *role = attribute_text(element, kAXRoleAttribute, 40);
            if (![role isEqualToString:@"AXRadioButton"]) {
                continue;
            }
            printf("ident: tab[%d]   hash=%-12lu wid=%-6u selected=%s title=%s\n", index++,
                   (unsigned long)CFHash(element), (unsigned)element_window_id(element),
                   [attribute_text(element, kAXValueAttribute, 8) UTF8String] ?: "?",
                   [attribute_text(element, kAXTitleAttribute, 40) UTF8String] ?: "");
        }
        CFRelease(tab_group);
    }
    CFRelease(window);
}

/// Walks `AXParent` from a token-addressed element and prints each ancestor's
/// role, window and hash. `hash - 16 * element_id` is the connection base, so an
/// ancestor whose hash is not in the same base as the starting element means the
/// tree crosses connections (which would refute "one base per window tree").
static void print_ancestors(pid_t pid, uint64_t element_id, int steps) {
    CFMutableDataRef token = CFDataCreateMutable(NULL, 0x14);
    CFDataIncreaseLength(token, 0x14);
    uint8_t *bytes = CFDataGetMutableBytePtr(token);
    *(uint32_t *)(bytes + 0x0) = (uint32_t)pid;
    *(uint32_t *)(bytes + 0x8) = 0x636f636f;
    memcpy(bytes + 0xc, &element_id, sizeof(uint64_t));
    AXUIElementRef element = _AXUIElementCreateWithRemoteToken(token);
    CFRelease(token);
    if (element == NULL) {
        printf("no element for pid %d element_id %llu\n", (int)pid,
               (unsigned long long)element_id);
        return;
    }
    printf("start element_id=%llu\n", (unsigned long long)element_id);
    for (int hop = 0; hop <= steps && element != NULL; hop++) {
        printf("  up[%d] hash=%-12lu base=%-12lu wid=%-6u role=%-14s title=%s\n", hop,
               (unsigned long)CFHash(element),
               (unsigned long)((long)CFHash(element) - 16 * (long)element_id),
               (unsigned)element_window_id(element),
               [attribute_text(element, kAXRoleAttribute, 40) UTF8String] ?: "?",
               [attribute_text(element, kAXTitleAttribute, 40) UTF8String] ?: "");
        CFTypeRef parent = NULL;
        if (AXUIElementCopyAttributeValue(element, kAXParentAttribute, &parent) !=
                kAXErrorSuccess ||
            parent == NULL || CFGetTypeID(parent) != AXUIElementGetTypeID()) {
            if (parent != NULL) {
                CFRelease(parent);
            }
            CFRelease(element);
            element = NULL;
            break;
        }
        CFRelease(element);
        element = (AXUIElementRef)parent;
    }
    if (element != NULL) {
        CFRelease(element);
    }
}

int main(int argc, const char *argv[]) {
    @autoreleasepool {
        if (argc < 2) {
            fprintf(stderr, "usage: ax_element_tree <bundle-id|pid:N> [maxDepth|seconds] "
                            "[children|windows|window|anchor|hold|watch|brute|survey|attrs|ident|ancestors]\n");
            return 2;
        }
        NSString *target = @(argv[1]);
        pid_t pid = 0;
        if ([target hasPrefix:@"pid:"]) {
            pid = (pid_t)[target substringFromIndex:4].intValue;
        } else {
            NSArray<NSRunningApplication *> *applications =
                [NSRunningApplication runningApplicationsWithBundleIdentifier:target];
            if (applications.count == 0) {
                fprintf(stderr, "not running: %s\n", argv[1]);
                return 1;
            }
            pid = applications.firstObject.processIdentifier;
        }
        int max_depth = argc > 2 ? atoi(argv[2]) : 4;
        const char *mode = argc > 3 ? argv[3] : "children";

        AXUIElementRef application = AXUIElementCreateApplication(pid);
        AXUIElementSetMessagingTimeout(application, 2.0);
        printf("# pid=%d target=%s mode=%s maxDepth=%d\n", pid, argv[1], mode, max_depth);

        if (strcmp(mode, "windows") == 0) {
            list_windows(application);
        } else if (strcmp(mode, "anchor") == 0) {
            print_anchors(application);
        } else if (strcmp(mode, "hold") == 0) {
            hold_anchor(application, max_depth > 0 ? max_depth : 15);
        } else if (strcmp(mode, "brute") == 0) {
            NSMutableArray<NSNumber *> *wanted = [NSMutableArray array];
            for (int i = 4; i < argc; i++) {
                [wanted addObject:@(atoi(argv[i]))];
            }
            brute_force_elements(pid, max_depth > 0 ? max_depth : 0x7fff, wanted);
        } else if (strcmp(mode, "ancestors") == 0) {
            print_ancestors(pid, argc > 4 ? strtoull(argv[4], NULL, 10) : 0,
                            max_depth > 0 ? max_depth : 8);
        } else if (strcmp(mode, "ident") == 0) {
            print_identities(application);
        } else if (strcmp(mode, "attrs") == 0) {
            audit_window_identity(application);
        } else if (strcmp(mode, "survey") == 0) {
            survey_elements(pid, max_depth > 0 ? max_depth : 0x7fff);
        } else if (strcmp(mode, "watch") == 0) {
            g_watch_pid = pid;
            g_watch_bundle = [target hasPrefix:@"pid:"] ? nil : target;
            // `watch_structure` owns the application element from here.
            watch_structure(application, max_depth > 0 ? max_depth : 600);
            return 0;
        } else if (strcmp(mode, "window") == 0) {
            CFArrayRef windows = copy_windows(application);
            if (windows == NULL || CFArrayGetCount(windows) == 0) {
                printf("no published window\n");
            } else {
                dump_element((AXUIElementRef)CFArrayGetValueAtIndex(
                                 windows, published_window_index(windows)),
                             0, max_depth);
            }
            if (windows != NULL) {
                CFRelease(windows);
            }
        } else {
            dump_element(application, 0, max_depth);
        }
        printf("# nodes=%d\n", g_nodes);
        CFRelease(application);
    }
    return 0;
}

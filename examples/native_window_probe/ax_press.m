// Read-only unless a mode says otherwise: read an application's menus, or press
// one of its accessibility actions.
//
// This is the only probe in the directory that performs actions, because the
// questions left open by the native-tab research need a native change with a
// known trigger: does a retained `AXTabGroup` survive a fullscreen round trip,
// does merging windows produce a window with two direct tab groups, does the
// retained anchor survive an application restart. Driving the change by hand
// leaves the trigger unattributable in a watch log.
//
// Build and run:
//
//   clang -fobjc-arc -Wall -Wextra -framework Cocoa -framework ApplicationServices \
//         -o /tmp/ax_press examples/native_window_probe/ax_press.m
//
//   /tmp/ax_press pid:836 menu-items Window     # list, presses nothing
//   /tmp/ax_press pid:836 menu File "New Finder Window"
//   /tmp/ax_press pid:836 menu Window "Merge All Windows"
//   /tmp/ax_press pid:836 fullscreen            # presses AXFullScreenButton
//   /tmp/ax_press pid:836 set-fullscreen false  # leaves fullscreen by attribute
//   /tmp/ax_press pid:836 close-tab tmp         # closes one known tab
//   /tmp/ax_press pid:836 close-window tmp      # closes one known window
//   /tmp/ax_press pid:836 select-tab 1          # selects the nth tab
//   /tmp/ax_press pid:836 set-minimized false   # restores a minimized window
//   /tmp/ax_press pid:836 press-element 116     # press a token-addressed element
//   /tmp/ax_press pid:836 raise-element 170     # AXRaise a token-addressed window
//
// `menu-items` reads the menu bar as published and never presses anything; the
// titles are visible while the menu is closed, so no menu has to be opened.
//
// Background: docs/research/native-tab-platform-observation-2026-09-11.md

#import <ApplicationServices/ApplicationServices.h>
#import <Cocoa/Cocoa.h>

extern AXError _AXUIElementGetWindow(AXUIElementRef element, CGWindowID *window_id);

static NSString *attribute_text(AXUIElementRef element, CFStringRef name) {
    CFTypeRef value = NULL;
    if (AXUIElementCopyAttributeValue(element, name, &value) != kAXErrorSuccess || !value) {
        return nil;
    }
    NSString *text = CFGetTypeID(value) == CFStringGetTypeID()
                         ? [(__bridge NSString *)value copy]
                         : [(__bridge id)value description];
    CFRelease(value);
    return text;
}

static NSArray *children(AXUIElementRef element) {
    CFTypeRef value = NULL;
    if (AXUIElementCopyAttributeValue(element, kAXChildrenAttribute, &value) != kAXErrorSuccess ||
        !value) {
        return @[];
    }
    NSMutableArray *items = [NSMutableArray array];
    if (CFGetTypeID(value) == CFArrayGetTypeID()) {
        CFArrayRef array = (CFArrayRef)value;
        for (CFIndex i = 0; i < CFArrayGetCount(array); i++) {
            CFTypeRef item = CFArrayGetValueAtIndex(array, i);
            if (CFGetTypeID(item) == AXUIElementGetTypeID()) {
                [items addObject:(__bridge id)item];
            }
        }
    }
    CFRelease(value);
    return items;
}

/// Returns a +1 element: the child list it was found in does not outlive the call.
static AXUIElementRef copy_first_with_title(AXUIElementRef parent, NSString *title) {
    for (id child in children(parent)) {
        AXUIElementRef element = (__bridge AXUIElementRef)child;
        if ([[attribute_text(element, kAXTitleAttribute) description] isEqualToString:title]) {
            return (AXUIElementRef)CFRetain((CFTypeRef)element);
        }
    }
    return NULL;
}

static AXUIElementRef first_menu_bar_item(AXUIElementRef application, NSString *title) {
    CFTypeRef bar = NULL;
    if (AXUIElementCopyAttributeValue(application, kAXMenuBarAttribute, &bar) != kAXErrorSuccess ||
        !bar) {
        return NULL;
    }
    AXUIElementRef found = copy_first_with_title((AXUIElementRef)bar, title);
    CFRelease(bar);
    return found;
}

/// Returns a +1 window belonging to the application.
static AXUIElementRef first_published_window(AXUIElementRef application) {
    CFTypeRef value = NULL;
    if (AXUIElementCopyAttributeValue(application, kAXWindowsAttribute, &value) != kAXErrorSuccess ||
        !value) {
        return NULL;
    }
    AXUIElementRef found = NULL;
    CFArrayRef windows = (CFArrayRef)value;
    for (CFIndex i = 0; i < CFArrayGetCount(windows); i++) {
        CFTypeRef item = CFArrayGetValueAtIndex(windows, i);
        if (CFGetTypeID(item) != AXUIElementGetTypeID()) {
            continue;
        }
        if ([[attribute_text((AXUIElementRef)item, kAXRoleAttribute) description]
                isEqualToString:@"AXWindow"]) {
            found = (AXUIElementRef)CFRetain(item);
            break;
        }
    }
    CFRelease(value);
    return found;
}

static int list_menu_items(AXUIElementRef application, NSString *menu_title) {
    AXUIElementRef bar_item = first_menu_bar_item(application, menu_title);
    if (bar_item == NULL) {
        fprintf(stderr, "no menu bar item titled %s\n", menu_title.UTF8String);
        return 1;
    }
    int listed = 0;
    for (id menu in children(bar_item)) {
        for (id item in children((__bridge AXUIElementRef)menu)) {
            AXUIElementRef element = (__bridge AXUIElementRef)item;
            NSString *title = attribute_text(element, kAXTitleAttribute);
            NSString *role = attribute_text(element, kAXRoleAttribute);
            if (title.length > 0) {
                printf("%s\t%s\n", role.UTF8String ?: "?", title.UTF8String);
                listed++;
            }
        }
    }
    CFRelease(bar_item);
    if (listed == 0) {
        fprintf(stderr, "menu %s listed no titled items\n", menu_title.UTF8String);
        return 1;
    }
    return 0;
}

static int press_menu_item(AXUIElementRef application, NSString *menu_title, NSString *item_title) {
    AXUIElementRef bar_item = first_menu_bar_item(application, menu_title);
    if (bar_item == NULL) {
        fprintf(stderr, "no menu bar item titled %s\n", menu_title.UTF8String);
        return 1;
    }
    // Opening the menu bar item is what publishes its items in some applications.
    AXUIElementPerformAction(bar_item, kAXPressAction);
    usleep(300 * 1000);
    AXUIElementRef item = NULL;
    for (id menu in children(bar_item)) {
        item = copy_first_with_title((__bridge AXUIElementRef)menu, item_title);
        if (item != NULL) {
            break;
        }
    }
    if (item == NULL) {
        fprintf(stderr, "no item titled %s under %s\n", item_title.UTF8String,
                menu_title.UTF8String);
        CFRelease(bar_item);
        return 1;
    }
    AXError error = AXUIElementPerformAction(item, kAXPressAction);
    printf("pressed %s > %s: err=%d\n", menu_title.UTF8String, item_title.UTF8String, (int)error);
    CFRelease(item);
    CFRelease(bar_item);
    return error == kAXErrorSuccess ? 0 : 1;
}

/// Sets the window's `AXFullScreen` attribute. Pressing the green button stops
/// working once the window is already fullscreen — that chrome is gone — so the
/// attribute is the way back out.
static int set_fullscreen(AXUIElementRef application, Boolean fullscreen) {
    AXUIElementRef window = first_published_window(application);
    if (window == NULL) {
        fprintf(stderr, "no published AXWindow\n");
        return 1;
    }
    CFTypeRef current = NULL;
    AXUIElementCopyAttributeValue(window, CFSTR("AXFullScreen"), &current);
    AXError error = AXUIElementSetAttributeValue(
        window, CFSTR("AXFullScreen"), fullscreen ? kCFBooleanTrue : kCFBooleanFalse);
    printf("AXFullScreen %s -> %s: err=%d\n", current != NULL ? "read" : "unread",
           fullscreen ? "true" : "false", (int)error);
    if (current != NULL) {
        CFRelease(current);
    }
    CFRelease(window);
    return error == kAXErrorSuccess ? 0 : 1;
}

/// Presses the close button of the tab whose `AXTitle` matches. Restores a window
/// after a probe-created tab, without synthetic keyboard input.
static int close_tab(AXUIElementRef application, NSString *title) {
    AXUIElementRef window = first_published_window(application);
    if (window == NULL) {
        fprintf(stderr, "no published AXWindow\n");
        return 1;
    }
    AXUIElementRef tab = NULL;
    for (id child in children(window)) {
        AXUIElementRef element = (__bridge AXUIElementRef)child;
        if (![[attribute_text(element, kAXRoleAttribute) description] isEqualToString:@"AXTabGroup"]) {
            continue;
        }
        tab = copy_first_with_title(element, title);
        break;
    }
    if (tab == NULL) {
        fprintf(stderr, "no tab titled %s\n", title.UTF8String);
        CFRelease(window);
        return 1;
    }
    AXUIElementRef close = NULL;
    for (id child in children(tab)) {
        AXUIElementRef element = (__bridge AXUIElementRef)child;
        if ([[attribute_text(element, kAXTitleAttribute) description] isEqualToString:@"Close tab"]) {
            close = (AXUIElementRef)CFRetain((CFTypeRef)element);
            break;
        }
    }
    if (close == NULL) {
        fprintf(stderr, "tab %s has no close button\n", title.UTF8String);
        CFRelease(tab);
        CFRelease(window);
        return 1;
    }
    AXError error = AXUIElementPerformAction(close, kAXPressAction);
    printf("closed tab %s: err=%d\n", title.UTF8String, (int)error);
    CFRelease(close);
    CFRelease(tab);
    CFRelease(window);
    return error == kAXErrorSuccess ? 0 : 1;
}

/// Presses the close button of the published window whose title matches.
extern AXUIElementRef _AXUIElementCreateWithRemoteToken(CFDataRef token);

/// Presses an element addressed by the remote token `(pid, element_id)`. This is
/// the only way to act on a window the application does not publish — including
/// one whose Space is not visible — and it is how yabai and Spool reach them.
static int press_element(pid_t pid, uint64_t element_id) {
    CFMutableDataRef token = CFDataCreateMutable(NULL, 0x14);
    CFDataIncreaseLength(token, 0x14);
    uint8_t *bytes = CFDataGetMutableBytePtr(token);
    *(uint32_t *)(bytes + 0x0) = (uint32_t)pid;
    *(uint32_t *)(bytes + 0x8) = 0x636f636f;
    memcpy(bytes + 0xc, &element_id, sizeof(uint64_t));
    AXUIElementRef element = _AXUIElementCreateWithRemoteToken(token);
    CFRelease(token);
    if (element == NULL) {
        fprintf(stderr, "no element for pid %d element_id %llu\n", (int)pid,
                (unsigned long long)element_id);
        return 1;
    }
    CGWindowID wid = 0;
    _AXUIElementGetWindow(element, &wid);
    AXError error = AXUIElementPerformAction(element, kAXPressAction);
    printf("pressed element_id=%llu wid=%u role=%s value=%s title=%s: err=%d\n",
           (unsigned long long)element_id, (unsigned)wid,
           [attribute_text(element, kAXRoleAttribute) description].UTF8String ?: "?",
           [attribute_text(element, kAXValueAttribute) description].UTF8String ?: "-",
           [attribute_text(element, kAXTitleAttribute) description].UTF8String ?: "?",
           (int)error);
    CFRelease(element);
    return error == kAXErrorSuccess ? 0 : 1;
}

/// Raises a token-addressed element (`AXRaise`) — the action that makes a window
/// key. `AXPress` is not supported on window elements (`kAXErrorActionUnsupported`,
/// -25206), so this is the way to bring one forward without synthetic input.
static int raise_element(pid_t pid, uint64_t element_id) {
    CFMutableDataRef token = CFDataCreateMutable(NULL, 0x14);
    CFDataIncreaseLength(token, 0x14);
    uint8_t *bytes = CFDataGetMutableBytePtr(token);
    *(uint32_t *)(bytes + 0x0) = (uint32_t)pid;
    *(uint32_t *)(bytes + 0x8) = 0x636f636f;
    memcpy(bytes + 0xc, &element_id, sizeof(uint64_t));
    AXUIElementRef element = _AXUIElementCreateWithRemoteToken(token);
    CFRelease(token);
    if (element == NULL) {
        fprintf(stderr, "no element for pid %d element_id %llu\n", (int)pid,
                (unsigned long long)element_id);
        return 1;
    }
    CGWindowID wid = 0;
    _AXUIElementGetWindow(element, &wid);
    AXError error = AXUIElementPerformAction(element, kAXRaiseAction);
    printf("raised element_id=%llu wid=%u role=%s: err=%d\n", (unsigned long long)element_id,
           (unsigned)wid,
           [attribute_text(element, kAXRoleAttribute) description].UTF8String ?: "?", (int)error);
    CFRelease(element);
    return error == kAXErrorSuccess ? 0 : 1;
}

static int close_window(AXUIElementRef application, NSString *title) {
    CFTypeRef value = NULL;
    if (AXUIElementCopyAttributeValue(application, kAXWindowsAttribute, &value) != kAXErrorSuccess ||
        !value) {
        fprintf(stderr, "AXWindows unavailable\n");
        return 1;
    }
    AXUIElementRef target = NULL;
    CFArrayRef windows = (CFArrayRef)value;
    for (CFIndex i = 0; i < CFArrayGetCount(windows); i++) {
        CFTypeRef item = CFArrayGetValueAtIndex(windows, i);
        if (CFGetTypeID(item) != AXUIElementGetTypeID()) {
            continue;
        }
        AXUIElementRef candidate = (AXUIElementRef)item;
        if ([[attribute_text(candidate, kAXTitleAttribute) description] isEqualToString:title]) {
            target = (AXUIElementRef)CFRetain((CFTypeRef)candidate);
            break;
        }
    }
    CFRelease(value);
    if (target == NULL) {
        fprintf(stderr, "no window titled %s\n", title.UTF8String);
        return 1;
    }
    AXUIElementRef close = NULL;
    for (id child in children(target)) {
        AXUIElementRef element = (__bridge AXUIElementRef)child;
        if ([[attribute_text(element, kAXSubroleAttribute) description]
                isEqualToString:@"AXCloseButton"]) {
            close = (AXUIElementRef)CFRetain((CFTypeRef)element);
            break;
        }
    }
    if (close == NULL) {
        fprintf(stderr, "window %s has no AXCloseButton\n", title.UTF8String);
        CFRelease(target);
        return 1;
    }
    AXError error = AXUIElementPerformAction(close, kAXPressAction);
    printf("closed window %s: err=%d\n", title.UTF8String, (int)error);
    CFRelease(close);
    CFRelease(target);
    return error == kAXErrorSuccess ? 0 : 1;
}

/// Presses the nth tab of the published window's tab group (0-based), so a tab
/// switch can be driven without synthetic keyboard input.
static int select_tab(AXUIElementRef application, int wanted) {
    AXUIElementRef window = first_published_window(application);
    if (window == NULL) {
        fprintf(stderr, "no published AXWindow\n");
        return 1;
    }
    AXUIElementRef tab = NULL;
    int index = 0;
    for (id child in children(window)) {
        AXUIElementRef group = (__bridge AXUIElementRef)child;
        if (![[attribute_text(group, kAXRoleAttribute) description] isEqualToString:@"AXTabGroup"]) {
            continue;
        }
        for (id candidate in children(group)) {
            AXUIElementRef element = (__bridge AXUIElementRef)candidate;
            if (![[attribute_text(element, kAXRoleAttribute) description]
                    isEqualToString:@"AXRadioButton"]) {
                continue;
            }
            if (index == wanted) {
                tab = (AXUIElementRef)CFRetain((CFTypeRef)element);
                break;
            }
            index++;
        }
        break;
    }
    if (tab == NULL) {
        fprintf(stderr, "no tab at index %d\n", wanted);
        CFRelease(window);
        return 1;
    }
    AXError error = AXUIElementPerformAction(tab, kAXPressAction);
    printf("selected tab %d (%s): err=%d\n", wanted,
           ([attribute_text(tab, kAXTitleAttribute) description].UTF8String) ?: "?", (int)error);
    CFRelease(tab);
    CFRelease(window);
    return error == kAXErrorSuccess ? 0 : 1;
}

/// Sets `AXMinimized`, the reversible counterpart of the Window > Minimize item.
static int set_minimized(AXUIElementRef application, Boolean minimized) {
    AXUIElementRef window = first_published_window(application);
    if (window == NULL) {
        fprintf(stderr, "no published AXWindow\n");
        return 1;
    }
    AXError error =
        AXUIElementSetAttributeValue(window, kAXMinimizedAttribute,
                                     minimized ? kCFBooleanTrue : kCFBooleanFalse);
    printf("AXMinimized -> %s: err=%d\n", minimized ? "true" : "false", (int)error);
    CFRelease(window);
    return error == kAXErrorSuccess ? 0 : 1;
}

static int press_fullscreen(AXUIElementRef application) {
    AXUIElementRef window = first_published_window(application);
    if (window == NULL) {
        fprintf(stderr, "no published AXWindow\n");
        return 1;
    }
    AXUIElementRef button = NULL;
    for (id child in children(window)) {
        AXUIElementRef element = (__bridge AXUIElementRef)child;
        NSString *subrole = attribute_text(element, kAXSubroleAttribute);
        if ([subrole isEqualToString:@"AXFullScreenButton"]) {
            button = (AXUIElementRef)CFRetain((CFTypeRef)element);
            break;
        }
    }
    CGWindowID window_id = 0;
    _AXUIElementGetWindow(window, &window_id);
    if (button == NULL) {
        fprintf(stderr, "no AXFullScreenButton on wid %u\n", (unsigned)window_id);
        CFRelease(window);
        return 1;
    }
    AXError error = AXUIElementPerformAction(button, kAXPressAction);
    printf("pressed AXFullScreenButton on wid %u: err=%d\n", (unsigned)window_id, (int)error);
    CFRelease(button);
    CFRelease(window);
    return error == kAXErrorSuccess ? 0 : 1;
}

int main(int argc, const char *argv[]) {
    @autoreleasepool {
        if (argc < 3) {
            fprintf(stderr, "usage: ax_press <bundle-id|pid:N> menu-items <menu> | menu <menu> "
                            "<item> | fullscreen | set-fullscreen true|false | "
                            "close-tab <title> | close-window <title> | select-tab <n> | "
                            "set-minimized true|false | press-element <element_id> | "
                            "raise-element <element_id>\n");
            return 2;
        }
        NSString *target = @(argv[1]);
        pid_t pid = 0;
        if ([target hasPrefix:@"pid:"]) {
            pid = (pid_t)[target substringFromIndex:4].intValue;
        } else {
            NSArray<NSRunningApplication *> *running =
                [NSRunningApplication runningApplicationsWithBundleIdentifier:target];
            if (running.count == 0) {
                fprintf(stderr, "not running: %s\n", argv[1]);
                return 1;
            }
            pid = running.firstObject.processIdentifier;
        }
        AXUIElementRef application = AXUIElementCreateApplication(pid);
        AXUIElementSetMessagingTimeout(application, 3.0);
        int status = 2;
        NSString *mode = @(argv[2]);
        if ([mode isEqualToString:@"menu-items"] && argc >= 4) {
            status = list_menu_items(application, @(argv[3]));
        } else if ([mode isEqualToString:@"menu"] && argc >= 5) {
            status = press_menu_item(application, @(argv[3]), @(argv[4]));
        } else if ([mode isEqualToString:@"fullscreen"]) {
            status = press_fullscreen(application);
        } else if ([mode isEqualToString:@"raise-element"] && argc >= 4) {
            status = raise_element(pid, strtoull(argv[3], NULL, 10));
        } else if ([mode isEqualToString:@"press-element"] && argc >= 4) {
            status = press_element(pid, strtoull(argv[3], NULL, 10));
        } else if ([mode isEqualToString:@"select-tab"] && argc >= 4) {
            status = select_tab(application, atoi(argv[3]));
        } else if ([mode isEqualToString:@"set-minimized"] && argc >= 4) {
            status = set_minimized(application, strcmp(argv[3], "true") == 0);
        } else if ([mode isEqualToString:@"close-window"] && argc >= 4) {
            status = close_window(application, @(argv[3]));
        } else if ([mode isEqualToString:@"close-tab"] && argc >= 4) {
            status = close_tab(application, @(argv[3]));
        } else if ([mode isEqualToString:@"set-fullscreen"] && argc >= 4) {
            status = set_fullscreen(application, strcmp(argv[3], "true") == 0);
        } else {
            fprintf(stderr, "unknown mode %s\n", mode.UTF8String);
        }
        CFRelease(application);
        return status;
    }
}

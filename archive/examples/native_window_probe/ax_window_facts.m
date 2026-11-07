// Read-only diagnostic: what an application says about each of its windows.
//
// Answers "which of these elements is a window, what does the application call
// it, and is it minimized or chromed?" — the AX half of an admission sample.
// Pair it with `space_window_lists.m` for the window server half, and with
// `spool window inspect <wid> --source native` for Space membership.
//
// Build and run:
//
//   clang -fobjc-arc -framework Cocoa -framework ApplicationServices \
//         -o /tmp/ax_window_facts examples/native_window_probe/ax_window_facts.m
//   /tmp/ax_window_facts 52681
//
// Per `AXWindows` element it prints the window number, role, subrole,
// `AXMinimized`, and whether the close/minimize buttons exist; then it lists the
// process's CoreGraphics surfaces (id, layer, bounds, alpha, onscreen) so "which
// window number is which window" is read, not inferred. Identity by window
// number was the point: an application can answer a different subrole for the
// same window depending on its state (see the research note linked below).
//
// `onscreen` is the window server's placement flag, not geometric visibility: a
// window can be flagged onscreen while sitting mostly outside the display, and a
// fully visible one can be flagged offscreen (measured on native tab surfaces —
// see docs/research/native-tab-platform-observation-2026-09-11.md). Desktop
// elements are excluded here on purpose.
//
// Background: docs/research/window-admission-rule-set-2026-09-18.md

#import <ApplicationServices/ApplicationServices.h>
#import <Cocoa/Cocoa.h>

extern AXError _AXUIElementGetWindow(AXUIElementRef element, CGWindowID *window_id);

static NSString *string_attribute(AXUIElementRef element, CFStringRef name) {
    CFTypeRef value = NULL;
    if (AXUIElementCopyAttributeValue(element, name, &value) != kAXErrorSuccess || !value) {
        return nil;
    }
    NSString *result = CFGetTypeID(value) == CFStringGetTypeID()
                           ? [(__bridge NSString *)value copy]
                           : nil;
    CFRelease(value);
    return result;
}

static const char *boolean_attribute(AXUIElementRef element, CFStringRef name) {
    CFTypeRef value = NULL;
    if (AXUIElementCopyAttributeValue(element, name, &value) != kAXErrorSuccess || !value) {
        return "?";
    }
    Boolean yes = CFGetTypeID(value) == CFBooleanGetTypeID() && CFBooleanGetValue(value);
    CFRelease(value);
    return yes ? "yes" : "no";
}

static const char *element_attribute(AXUIElementRef element, CFStringRef name) {
    CFTypeRef value = NULL;
    AXError error = AXUIElementCopyAttributeValue(element, name, &value);
    if (value) {
        CFRelease(value);
    }
    if (error == kAXErrorSuccess) {
        return "present";
    }
    return error == kAXErrorNoValue ? "absent" : "err";
}

int main(int argc, const char *argv[]) {
    if (argc < 2) {
        fprintf(stderr, "usage: ax_window_facts <pid>\n");
        return 2;
    }
    pid_t pid = (pid_t)atoi(argv[1]);
    AXUIElementRef application = AXUIElementCreateApplication(pid);
    AXUIElementSetMessagingTimeout(application, 2.0);

    CFTypeRef windows = NULL;
    if (AXUIElementCopyAttributeValue(application, kAXWindowsAttribute, &windows) !=
            kAXErrorSuccess ||
        !windows) {
        printf("pid %d: AXWindows unavailable\n", pid);
        return 0;
    }
    CFIndex count = CFArrayGetCount((CFArrayRef)windows);
    printf("pid %d: AXWindows count=%ld\n", pid, (long)count);
    for (CFIndex i = 0; i < count; i++) {
        AXUIElementRef window = (AXUIElementRef)CFArrayGetValueAtIndex((CFArrayRef)windows, i);
        CGWindowID window_id = 0;
        _AXUIElementGetWindow(window, &window_id);
        NSString *role = string_attribute(window, kAXRoleAttribute);
        NSString *subrole = string_attribute(window, kAXSubroleAttribute);
        printf("  [%ld] wid=%-6u role=%-12s subrole=%-18s minimized=%-4s close=%-8s minimize=%-8s\n",
               (long)i, (unsigned)window_id, role.UTF8String ?: "?",
               subrole.UTF8String ?: "?", boolean_attribute(window, kAXMinimizedAttribute),
               element_attribute(window, kAXCloseButtonAttribute),
               element_attribute(window, kAXMinimizeButtonAttribute));
    }

    CFArrayRef surfaces = CGWindowListCopyWindowInfo(
        kCGWindowListOptionAll | kCGWindowListExcludeDesktopElements, kCGNullWindowID);
    printf("pid %d: CoreGraphics surfaces\n", pid);
    for (CFIndex i = 0; i < CFArrayGetCount(surfaces); i++) {
        CFDictionaryRef description = CFArrayGetValueAtIndex(surfaces, i);
        CFNumberRef owner = CFDictionaryGetValue(description, kCGWindowOwnerPID);
        int owner_pid = 0;
        if (owner) {
            CFNumberGetValue(owner, kCFNumberIntType, &owner_pid);
        }
        if (owner_pid != pid) {
            continue;
        }
        CFNumberRef number = CFDictionaryGetValue(description, kCGWindowNumber);
        CFNumberRef layer = CFDictionaryGetValue(description, kCGWindowLayer);
        CFNumberRef alpha = CFDictionaryGetValue(description, kCGWindowAlpha);
        CFBooleanRef onscreen = CFDictionaryGetValue(description, kCGWindowIsOnscreen);
        CFDictionaryRef bounds = CFDictionaryGetValue(description, kCGWindowBounds);
        int window_id = 0;
        int window_layer = 0;
        double window_alpha = 0;
        if (number) {
            CFNumberGetValue(number, kCFNumberIntType, &window_id);
        }
        if (layer) {
            CFNumberGetValue(layer, kCFNumberIntType, &window_layer);
        }
        if (alpha) {
            CFNumberGetValue(alpha, kCFNumberDoubleType, &window_alpha);
        }
        CGRect frame = CGRectNull;
        if (bounds) {
            CGRectMakeWithDictionaryRepresentation(bounds, &frame);
        }
        printf("  id=%-6d layer=%-4d %0.fx%.0f @(%.0f,%.0f) alpha=%.2f onscreen=%s\n", window_id,
               window_layer, frame.size.width, frame.size.height, frame.origin.x,
               frame.origin.y, window_alpha,
               onscreen != NULL && CFBooleanGetValue(onscreen) ? "yes" : "no");
    }
    return 0;
}

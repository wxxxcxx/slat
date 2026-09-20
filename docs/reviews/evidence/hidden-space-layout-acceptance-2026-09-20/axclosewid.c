// axclosewid — close ONE window identified by its native CGWindowID.
//
// The window is resolved through _AXUIElementGetWindow (the same positive
// binding the acceptance probe uses), never by title and never by geometry.
// Only the owned fixture's own WID is ever passed in, so this helper can only
// ever close the driver's own window.
//
// build: clang -O2 -o axclosewid axclosewid.c \
//          -framework ApplicationServices -framework CoreFoundation
// run:   ./axclosewid <pid> <wid>

#include <ApplicationServices/ApplicationServices.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

extern AXError _AXUIElementGetWindow(AXUIElementRef element, CGWindowID *identifier);

static CFTypeRef attr(AXUIElementRef e, CFStringRef n) {
    CFTypeRef v = NULL;
    if (AXUIElementCopyAttributeValue(e, n, &v) != kAXErrorSuccess) return NULL;
    return v;
}

int main(int argc, char **argv) {
    if (argc < 3) {
        fprintf(stderr, "usage: axclosewid <pid> <wid>\n");
        return 2;
    }
    pid_t pid = (pid_t)atoi(argv[1]);
    CGWindowID want = (CGWindowID)strtoul(argv[2], NULL, 10);
    AXUIElementRef app = AXUIElementCreateApplication(pid);
    if (!app) {
        fprintf(stderr, "AXUIElementCreateApplication failed\n");
        return 3;
    }
    CFTypeRef wins = attr(app, kAXWindowsAttribute);
    CFIndex n = (wins && CFGetTypeID(wins) == CFArrayGetTypeID()) ? CFArrayGetCount((CFArrayRef)wins) : 0;
    for (CFIndex i = 0; i < n; i++) {
        AXUIElementRef w = (AXUIElementRef)CFArrayGetValueAtIndex((CFArrayRef)wins, i);
        CGWindowID got = 0;
        if (_AXUIElementGetWindow(w, &got) != kAXErrorSuccess || got != want) continue;
        AXUIElementRef button = NULL;
        if (AXUIElementCopyAttributeValue(w, kAXCloseButtonAttribute, (CFTypeRef *)&button) !=
                kAXErrorSuccess ||
            !button) {
            printf("{\"wid\":%u,\"closed\":false,\"reason\":\"no_close_button\"}\n", (unsigned)want);
            return 5;
        }
        AXError e = AXUIElementPerformAction(button, kAXPressAction);
        CFRelease(button);
        printf("{\"wid\":%u,\"closed\":%s,\"press_rc\":%d}\n", (unsigned)want,
               e == kAXErrorSuccess ? "true" : "false", (int)e);
        if (wins) CFRelease(wins);
        CFRelease(app);
        return e == kAXErrorSuccess ? 0 : 6;
    }
    printf("{\"wid\":%u,\"closed\":false,\"reason\":\"wid_not_bound_in_axwindows\",\"count\":%d}\n",
           (unsigned)want, (int)n);
    if (wins) CFRelease(wins);
    CFRelease(app);
    return 7;
}

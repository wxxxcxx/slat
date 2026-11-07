#include <ApplicationServices/ApplicationServices.h>
#include <stdio.h>
#include <stdlib.h>
// Private API used by accessibility tooling: maps an AXUIElement window to its
// WindowServer (CG) window id. Declared explicitly because it is not in the
// public headers; this is the native identity binding, NOT geometry matching.
extern AXError _AXUIElementGetWindow(AXUIElementRef element, CGWindowID *out);
int main(int argc, char **argv) {
    if (argc < 2) { fprintf(stderr, "usage: axwinid <pid> [index]\n"); return 2; }
    int pid = atoi(argv[1]);
    AXUIElementRef app = AXUIElementCreateApplication(pid);
    CFTypeRef wins = NULL;
    if (AXUIElementCopyAttributeValue(app, kAXWindowsAttribute, &wins) != kAXErrorSuccess || !wins) {
        printf("AX windows: 0 (read failed)\n"); return 0;
    }
    CFIndex n = CFArrayGetCount((CFArrayRef)wins);
    printf("AX windows: %ld\n", (long)n);
    for (CFIndex i = 0; i < n; i++) {
        AXUIElementRef w = (AXUIElementRef)CFArrayGetValueAtIndex((CFArrayRef)wins, i);
        CGWindowID cg = 0;
        AXError e = _AXUIElementGetWindow(w, &cg);
        printf("  ax[%ld] _AXUIElementGetWindow err=%d cg=%u\n", (long)i, (int)e, (unsigned)cg);
    }
    CFTypeRef f = NULL;
    if (AXUIElementCopyAttributeValue(app, kAXFocusedWindowAttribute, &f) == kAXErrorSuccess && f) {
        CGWindowID cg = 0;
        AXError e = _AXUIElementGetWindow((AXUIElementRef)f, &cg);
        printf("FOCUSED err=%d cg=%u\n", (int)e, (unsigned)cg);
    } else {
        printf("FOCUSED read failed\n");
    }
    return 0;
}

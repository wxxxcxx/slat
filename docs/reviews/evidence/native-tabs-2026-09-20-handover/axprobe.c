// AX probe: dump window list (and tab groups) for a pid.
#include <ApplicationServices/ApplicationServices.h>
#include <stdio.h>
#include <stdlib.h>

static void dump(CFTypeRef v, int depth);

static void cfstr(CFTypeRef v, char *buf, size_t n) {
    buf[0] = 0;
    if (v && CFGetTypeID(v) == CFStringGetTypeID())
        CFStringGetCString((CFStringRef)v, buf, n, kCFStringEncodingUTF8);
}

static void dump(CFTypeRef v, int depth) {
    if (!v) return;
    char b[512];
    CFTypeID t = CFGetTypeID(v);
    if (t == CFStringGetTypeID()) { cfstr(v, b, sizeof b); printf("%*s\"%s\"\n", depth, "", b); }
    else if (t == CFNumberGetTypeID()) {
        double d = 0; CFNumberGetValue((CFNumberRef)v, kCFNumberDoubleType, &d);
        printf("%*s%g\n", depth, "", d);
    } else if (t == CFBooleanGetTypeID()) printf("%*s%s\n", depth, "", CFBooleanGetValue((CFBooleanRef)v) ? "true" : "false");
    else if (t == CFArrayGetTypeID()) {
        CFIndex n = CFArrayGetCount((CFArrayRef)v);
        printf("%*s[array %ld]\n", depth, "", (long)n);
        for (CFIndex i = 0; i < n; i++) dump(CFArrayGetValueAtIndex((CFArrayRef)v, i), depth + 2);
    } else printf("%*s<%s>\n", depth, "", "other");
}

static CFTypeRef attr(AXUIElementRef e, CFStringRef name) {
    CFTypeRef v = NULL;
    if (AXUIElementCopyAttributeValue(e, name, &v) != kAXErrorSuccess) return NULL;
    return v;
}

int main(int argc, char **argv) {
    if (argc < 2) { fprintf(stderr, "usage: axprobe <pid>\n"); return 2; }
    int pid = atoi(argv[1]);
    AXUIElementRef app = AXUIElementCreateApplication(pid);
    CFTypeRef wins = attr(app, kAXWindowsAttribute);
    CFIndex n = wins ? CFArrayGetCount((CFArrayRef)wins) : 0;
    printf("AX windows: %ld\n", (long)n);
    for (CFIndex i = 0; i < n; i++) {
        AXUIElementRef w = (AXUIElementRef)CFArrayGetValueAtIndex((CFArrayRef)wins, i);
        char title[256], subrole[128], role[128];
        cfstr(attr(w, kAXTitleAttribute), title, sizeof title);
        cfstr(attr(w, kAXSubroleAttribute), subrole, sizeof subrole);
        cfstr(attr(w, kAXRoleAttribute), role, sizeof role);
        printf("  win[%ld] role=%s subrole=%s title=\"%s\"\n", (long)i, role, subrole, title);
        CFTypeRef num = attr(w, CFSTR("AXWindowNumber"));
        if (num) { int v = 0; CFNumberGetValue((CFNumberRef)num, kCFNumberIntType, &v); printf("    AXWindowNumber=%d\n", v); }
        CFTypeRef tabs = attr(w, kAXTabsAttribute);
        if (tabs) { printf("    tabs=%ld\n", (long)CFArrayGetCount((CFArrayRef)tabs)); }
        CFTypeRef tb = attr(w, CFSTR("AXTabBar"));
        printf("    AXTabBar=%s\n", tb ? "present" : "absent");
        for (CFStringRef k = kAXPositionAttribute; k; k = NULL) {
            CFTypeRef p = attr(w, k);
            if (p && CFGetTypeID(p) == AXValueGetTypeID()) {
                CGPoint pt = {0, 0}; AXValueGetValue((AXValueRef)p, kAXValueCGPointType, &pt);
                printf("    pos=(%g,%g)\n", pt.x, pt.y);
            }
        }
        for (CFStringRef k = kAXSizeAttribute; k; k = NULL) {
            CFTypeRef p = attr(w, k);
            if (p && CFGetTypeID(p) == AXValueGetTypeID()) {
                CGSize s = {0, 0}; AXValueGetValue((AXValueRef)p, kAXValueCGSizeType, &s);
                printf("    size=(%g,%g)\n", s.width, s.height);
            }
        }
    }
    return 0;
}

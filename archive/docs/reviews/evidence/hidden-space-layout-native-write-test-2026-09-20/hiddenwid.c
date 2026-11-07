// Minimal hidden-Space native write test. EXACT-WID BINDING ONLY.
//
// The target AX window element is bound to its real CGWindowID through the
// private _AXUIElementGetWindow symbol (the helper proven at
// /tmp/spool-native-tab-verify2/axwinid.c, whose binary still runs). Neither
// AXWindowNumber nor title matching is used anywhere in this file: both are
// unreliable (Ghostty reports kAXErrorAttributeUnsupported for AXWindowNumber,
// and titles are not unique), and neither is an identity.
//
// build: clang -O2 -o hiddenwid hiddenwid.c \
//          -framework ApplicationServices -framework CoreGraphics -framework CoreFoundation
// run:   ./hiddenwid <pid> <wid> <gatefile> <x> <y> <w> <h>
//
// Reads and writes go only to ApplicationServices / CoreGraphics. The Spool CLI
// is never invoked here.

#include <ApplicationServices/ApplicationServices.h>
#include <CoreGraphics/CoreGraphics.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

// Private API, declared locally. Returns the window's real CGWindowID.
extern AXError _AXUIElementGetWindow(AXUIElementRef element, CGWindowID *identifier);

static const char *axname(AXError e) {
    switch (e) {
    case kAXErrorSuccess: return "kAXErrorSuccess";
    case kAXErrorFailure: return "kAXErrorFailure";
    case kAXErrorIllegalArgument: return "kAXErrorIllegalArgument";
    case kAXErrorInvalidUIElement: return "kAXErrorInvalidUIElement";
    case kAXErrorCannotComplete: return "kAXErrorCannotComplete";
    case kAXErrorAttributeUnsupported: return "kAXErrorAttributeUnsupported";
    case kAXErrorNoValue: return "kAXErrorNoValue";
    case kAXErrorAPIDisabled: return "kAXErrorAPIDisabled";
    default: return "kAXErrorOther";
    }
}

static void stamp(char *b, size_t n) {
    time_t t = time(NULL);
    struct tm m;
    localtime_r(&t, &m);
    strftime(b, n, "%Y-%m-%dT%H:%M:%S%z", &m);
}

// Every CFNumber is read into a 64-bit temporary and narrowed explicitly.
// Reading directly into a 32-bit pid_t/int with kCFNumberSInt64Type writes 8
// bytes through a 4-byte pointer and corrupts the neighbouring stack slot.
static long long cfnum(CFDictionaryRef d, CFStringRef key, int *present) {
    CFNumberRef n = CFDictionaryGetValue(d, key);
    if (!n || CFGetTypeID(n) != CFNumberGetTypeID()) {
        if (present) *present = 0;
        return 0;
    }
    long long v = 0;
    CFNumberGetValue(n, kCFNumberSInt64Type, &v);
    if (present) *present = 1;
    return v;
}

static CFTypeRef attr(AXUIElementRef e, CFStringRef n) {
    CFTypeRef v = NULL;
    if (AXUIElementCopyAttributeValue(e, n, &v) != kAXErrorSuccess) return NULL;
    return v;
}

// Resolve the AX element whose real CGWindowID equals `want`.
static AXUIElementRef element_for_wid(pid_t pid, CGWindowID want, int *count) {
    AXUIElementRef app = AXUIElementCreateApplication(pid);
    CFTypeRef wins = attr(app, kAXWindowsAttribute);
    CFIndex n = wins ? CFArrayGetCount((CFArrayRef)wins) : 0;
    if (count) *count = (int)n;
    AXUIElementRef found = NULL;
    for (CFIndex i = 0; i < n; i++) {
        AXUIElementRef w = (AXUIElementRef)CFArrayGetValueAtIndex((CFArrayRef)wins, i);
        CGWindowID got = 0;
        if (_AXUIElementGetWindow(w, &got) == kAXErrorSuccess && got == want) {
            found = w;
            CFRetain(found);
            break;
        }
    }
    if (wins) CFRelease(wins);
    CFRelease(app);
    return found;
}

static void read_geom(AXUIElementRef el, CGPoint *p, CGSize *s, AXError *rp, AXError *rs) {
    *rp = kAXErrorSuccess;
    *rs = kAXErrorSuccess;
    CFTypeRef pv = attr(el, kAXPositionAttribute);
    if (pv && CFGetTypeID(pv) == AXValueGetTypeID())
        AXValueGetValue((AXValueRef)pv, kAXValueCGPointType, p);
    else *rp = pv ? kAXErrorIllegalArgument : kAXErrorNoValue;
    if (pv) CFRelease(pv);
    CFTypeRef sv = attr(el, kAXSizeAttribute);
    if (sv && CFGetTypeID(sv) == AXValueGetTypeID())
        AXValueGetValue((AXValueRef)sv, kAXValueCGSizeType, s);
    else *rs = sv ? kAXErrorIllegalArgument : kAXErrorNoValue;
    if (sv) CFRelease(sv);
}

// Independent channel: WindowServer geometry for one WID.
static int cg_geom(CGWindowID wid, double *x, double *y, double *w, double *h, int *onscreen, int *layer) {
    CFArrayRef all = CGWindowListCopyWindowInfo(
        kCGWindowListOptionAll | kCGWindowListExcludeDesktopElements, kCGNullWindowID);
    CFArrayRef onc = CGWindowListCopyWindowInfo(
        kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements, kCGNullWindowID);
    if (!all) return 0;
    CFIndex n = CFArrayGetCount(all);
    int found = 0;
    for (CFIndex i = 0; i < n; i++) {
        CFDictionaryRef d = CFArrayGetValueAtIndex(all, i);
        int has = 0;
        long long num = cfnum(d, kCGWindowNumber, &has);
        if (!has || num != (long long)wid) continue;
        CFDictionaryRef b = CFDictionaryGetValue(d, kCGWindowBounds);
        CGRect r;
        if (b && CGRectMakeWithDictionaryRepresentation(b, &r)) {
            *x = r.origin.x; *y = r.origin.y; *w = r.size.width; *h = r.size.height;
        }
        int has_layer = 0;
        long long layer_v = cfnum(d, kCGWindowLayer, &has_layer);
        *layer = has_layer ? (int)layer_v : -1;
        found = 1;
        break;
    }
    *onscreen = 0;
    if (onc) {
        CFIndex m = CFArrayGetCount(onc);
        for (CFIndex i = 0; i < m; i++) {
            CFDictionaryRef d = CFArrayGetValueAtIndex(onc, i);
            int has = 0;
            long long num = cfnum(d, kCGWindowNumber, &has);
            if (has && num == (long long)wid) { *onscreen = 1; break; }
        }
        CFRelease(onc);
    }
    CFRelease(all);
    return found;
}

// Global focus: WindowServer front-to-back first layer-0 owner, plus System
// Events as an independent second opinion. Neither reads Spool state.
static void print_focus(void) {
    long long pid = -1, wid = -1;
    CFArrayRef onc = CGWindowListCopyWindowInfo(
        kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements, kCGNullWindowID);
    if (onc) {
        CFIndex n = CFArrayGetCount(onc);
        for (CFIndex i = 0; i < n; i++) {
            CFDictionaryRef d = CFArrayGetValueAtIndex(onc, i);
            int has_layer = 0;
            long long layer = cfnum(d, kCGWindowLayer, &has_layer);
            if (!has_layer || layer != 0) continue;
            pid = cfnum(d, kCGWindowOwnerPID, NULL);
            wid = cfnum(d, kCGWindowNumber, NULL);
            break;
        }
        CFRelease(onc);
    }
    int se = -1;
    FILE *p = popen("/usr/bin/osascript -e 'tell application \"System Events\" to get unix id of first application process whose frontmost is true' 2>/dev/null", "r");
    if (p) { if (fscanf(p, "%d", &se) != 1) se = -1; pclose(p); }
    printf("{\"frontmost_pid_cg_order\":%lld,\"frontmost_wid_cg\":%lld,\"frontmost_pid_system_events\":%d}",
           pid, wid, se);
}

static void sample(const char *phase, AXUIElementRef el, CGWindowID wid, int *ax_count) {
    char ts[64];
    stamp(ts, sizeof ts);
    CGPoint p = {0, 0};
    CGSize s = {0, 0};
    AXError rp, rs;
    read_geom(el, &p, &s, &rp, &rs);
    printf("{\"phase\":\"%s\",\"ts\":\"%s\",\"ax_read\":{\"x\":%.1f,\"y\":%.1f,\"w\":%.1f,\"h\":%.1f,"
           "\"position_rc\":\"%s\",\"size_rc\":\"%s\"}",
           phase, ts, p.x, p.y, s.width, s.height, axname(rp), axname(rs));
    double x, y, w, h;
    int onscreen = 0, layer = -1;
    if (cg_geom(wid, &x, &y, &w, &h, &onscreen, &layer))
        printf(",\"cg_read\":{\"x\":%.1f,\"y\":%.1f,\"w\":%.1f,\"h\":%.1f,\"onscreen\":%s,\"layer\":%d}",
               x, y, w, h, onscreen ? "true" : "false", layer);
    else
        printf(",\"cg_read\":null");
    printf(",\"focus\":"); print_focus();
    printf("}\n");
    fflush(stdout);
    (void)ax_count;
}

int main(int argc, char **argv) {
    if (argc < 4) {
        fprintf(stderr, "usage: hiddenwid <pid> <wid> <gatefile> [x y w h]\n");
        return 1;
    }
    pid_t pid = (pid_t)atoi(argv[1]);
    CGWindowID wid = (CGWindowID)strtoul(argv[2], NULL, 10);
    const char *gate = argv[3];
    double x = argc > 7 ? atof(argv[4]) : 300;
    double y = argc > 7 ? atof(argv[5]) : 200;
    double w = argc > 7 ? atof(argv[6]) : 700;
    double h = argc > 7 ? atof(argv[7]) : 500;
    char ts[64];

    stamp(ts, sizeof ts);
    printf("{\"phase\":\"start\",\"ts\":\"%s\",\"pid\":%d,\"target_wid\":%u,\"ax_trusted\":%s}\n",
           ts, (int)pid, wid, AXIsProcessTrusted() ? "true" : "false");

    int count = -1;
    AXUIElementRef el = element_for_wid(pid, wid, &count);
    stamp(ts, sizeof ts);
    printf("{\"phase\":\"resolve_visible\",\"ts\":\"%s\",\"axwindows_count\":%d,\"bound_by_wid\":%s}\n",
           ts, count, el ? "true" : "false");
    fflush(stdout);
    if (!el) { fprintf(stderr, "could not bind AX element to WID %u\n", wid); return 2; }

    sample("baseline_visible", el, wid, &count);

    // Wait for the external actor to have switched Spaces. If the gate never
    // opens the source Space was never hidden, so attempting the write would
    // produce a meaningless "visible write" result. Abort instead of writing.
    double waited = 0;
    int gated = 0;
    while (waited < 120) {
        FILE *f = fopen(gate, "r");
        if (f) { fclose(f); gated = 1; break; }
        usleep(100000);
        waited += 0.1;
    }
    stamp(ts, sizeof ts);
    printf("{\"phase\":\"gate_opened\",\"ts\":\"%s\",\"waited_s\":%.1f,\"gate_seen\":%s}\n",
           ts, waited, gated ? "true" : "false");
    fflush(stdout);
    if (!gated) {
        printf("{\"phase\":\"aborted\",\"reason\":\"gate file never appeared; source Space "
               "was not confirmed hidden, refusing to write\"}\n");
        CFRelease(el);
        return 3;
    }

    sample("hidden_immediate", el, wid, &count);
    usleep(1500000);
    sample("hidden_settled", el, wid, &count);

    // Detect re-resolvability while hidden, using the WID binding only.
    int cnt2 = -1;
    AXUIElementRef probe = element_for_wid(pid, wid, &cnt2);
    stamp(ts, sizeof ts);
    printf("{\"phase\":\"reresolve_while_hidden\",\"ts\":\"%s\",\"axwindows_count\":%d,\"bound\":%s}\n",
           ts, cnt2, probe ? "true" : "false");
    if (probe) CFRelease(probe);
    fflush(stdout);

    // The write under test: position then size. No AXRaise, no activation,
    // no Space command, no app-level focus change.
    CGPoint np = {x, y};
    CGSize ns = {w, h};
    AXValueRef pv = AXValueCreate(kAXValueTypeCGPoint, &np);
    AXError rc_p = AXUIElementSetAttributeValue(el, kAXPositionAttribute, pv);
    CFRelease(pv);
    AXValueRef sv = AXValueCreate(kAXValueTypeCGSize, &ns);
    AXError rc_s = AXUIElementSetAttributeValue(el, kAXSizeAttribute, sv);
    CFRelease(sv);
    stamp(ts, sizeof ts);
    printf("{\"phase\":\"hidden_write\",\"ts\":\"%s\",\"requested\":{\"x\":%.1f,\"y\":%.1f,\"w\":%.1f,\"h\":%.1f},"
           "\"AXPosition\":{\"rc\":\"%s\",\"code\":%d},\"AXSize\":{\"rc\":\"%s\",\"code\":%d}}\n",
           ts, x, y, w, h, axname(rc_p), (int)rc_p, axname(rc_s), (int)rc_s);
    fflush(stdout);

    usleep(1500000);
    sample("hidden_after_write", el, wid, &count);

    CFRelease(el);
    printf("{\"phase\":\"done\"}\n");
    return 0;
}

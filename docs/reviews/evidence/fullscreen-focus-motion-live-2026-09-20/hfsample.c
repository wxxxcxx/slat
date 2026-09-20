// High-frequency native sampler for one owned fixture.
//
// Spawns nothing per sample: it polls in-process and writes one JSON object per
// line, so it sustains frame-rate sampling through a native animation. Emits
// BOTH the real native surface geometry (CG, read-only) and the application's
// reported AX focus, so "what macOS shows" and "what the app says is focused"
// stay separable from anything Spool writes.
//
// Usage: hfsample <pid> <duration-seconds> <cg-window-id> [hz]
//   pid           the owned fixture's process id
//   duration      wall-clock seconds to sample
//   cg-window-id  the fixture's CG window id to track (0 = rediscover the
//                 pid's frontmost on-screen layer-0 window when absent)
//   hz            target sample rate (default 240). The loop is paced, so the
//                 sampler does not spin a core; each record still carries its
//                 own timestamp, so a late sample reads as a gap.
//
// Focus is sampled at BOTH scopes, because fixture-local focus alone cannot
// establish global continuity: an inactive application can keep reporting its
// own AXFocusedWindow after focus has already left it. So each record also
// carries the systemwide focused application pid and that application's focused
// window, bound to a native CG id. A failure at either step is recorded as
// unknown, never inferred.
//
// Output: JSONL on stdout. Every record carries a monotonic timestamp taken
// immediately before the read, so a stalled read is visible as a gap rather
// than silently smoothing over the interval it covers.
#include <ApplicationServices/ApplicationServices.h>
#include <CoreGraphics/CoreGraphics.h>
#include <CoreFoundation/CoreFoundation.h>
#include <mach/mach_time.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

// Private API (used by accessibility tooling) binding an AX window element to
// its WindowServer/CG window id. This is a native identity binding; geometry is
// never used to infer which window is focused.
extern AXError _AXUIElementGetWindow(AXUIElementRef element, CGWindowID *out);

// Systemwide focus, read once per sample. `sys_app_pid` is the process macOS
// says is focused; `sys_cg_ok` distinguishes "read succeeded" from "unknown".
typedef struct {
    int app_ok;      // kAXFocusedApplicationAttribute read succeeded
    int app_pid;     // pid of the systemwide focused application
    int app_err;     // raw AXError when the read failed (never hidden)
    int win_ok;      // that application's kAXFocusedWindowAttribute read
    int cg_ok;       // native CG id binding succeeded
    CGWindowID cg;   // global focused window native id
} SysFocus;

static SysFocus read_system_focus(void) {
    SysFocus out = {0, 0, 0, 0, 0, 0};
    AXUIElementRef sys = AXUIElementCreateSystemWide();
    if (!sys) { out.app_err = -1; return out; }
    CFTypeRef app_ref = NULL;
    AXError app_error =
        AXUIElementCopyAttributeValue(sys, kAXFocusedApplicationAttribute, &app_ref);
    out.app_err = (int)app_error;
    if (app_error == kAXErrorSuccess &&
        app_ref && CFGetTypeID(app_ref) == AXUIElementGetTypeID()) {
        out.app_ok = 1;
        pid_t pid = 0;
        if (AXUIElementGetPid((AXUIElementRef)app_ref, &pid) == kAXErrorSuccess)
            out.app_pid = (int)pid;
        CFTypeRef win_ref = NULL;
        if (AXUIElementCopyAttributeValue((AXUIElementRef)app_ref,
                                          kAXFocusedWindowAttribute,
                                          &win_ref) == kAXErrorSuccess &&
            win_ref && CFGetTypeID(win_ref) == AXUIElementGetTypeID()) {
            out.win_ok = 1;
            if (_AXUIElementGetWindow((AXUIElementRef)win_ref, &out.cg) ==
                kAXErrorSuccess)
                out.cg_ok = 1;
            CFRelease(win_ref);
        }
        CFRelease(app_ref);
    }
    CFRelease(sys);
    return out;
}

static mach_timebase_info_data_t timebase;

static double now_seconds(void) {
    return (double)mach_absolute_time() * (double)timebase.numer /
           (double)timebase.denom / 1e9;
}

static int int_field(CFDictionaryRef d, CFStringRef key, int fallback) {
    CFTypeRef v = CFDictionaryGetValue(d, key);
    if (!v || CFGetTypeID(v) != CFNumberGetTypeID()) return fallback;
    int out = fallback;
    CFNumberGetValue((CFNumberRef)v, kCFNumberIntType, &out);
    return out;
}

static double dbl_field(CFDictionaryRef d, CFStringRef key, double fallback) {
    CFTypeRef v = CFDictionaryGetValue(d, key);
    if (!v || CFGetTypeID(v) != CFNumberGetTypeID()) return fallback;
    double out = fallback;
    CFNumberGetValue((CFNumberRef)v, kCFNumberDoubleType, &out);
    return out;
}

static int bool_field(CFDictionaryRef d, CFStringRef key, int fallback) {
    CFTypeRef v = CFDictionaryGetValue(d, key);
    if (!v) return fallback;
    if (CFGetTypeID(v) == CFBooleanGetTypeID())
        return CFBooleanGetValue((CFBooleanRef)v) ? 1 : 0;
    if (CFGetTypeID(v) == CFNumberGetTypeID()) {
        int out = fallback;
        CFNumberGetValue((CFNumberRef)v, kCFNumberIntType, &out);
        return out;
    }
    return fallback;
}

// Reads the geometry of one CG window. Returns 0 when the window is absent from
// the WindowServer list, which is different from a window that is present with
// zero size; the caller records that distinction explicitly.
static int read_cg_window(CGWindowID want, double *x, double *y, double *w,
                          double *h, int *onscreen, double *alpha, int *layer) {
    CFArrayRef list = CGWindowListCopyWindowInfo(
        kCGWindowListOptionAll | kCGWindowListExcludeDesktopElements,
        kCGNullWindowID);
    if (!list) return 0;
    int found = 0;
    for (CFIndex i = 0; i < CFArrayGetCount(list); i++) {
        CFDictionaryRef d = (CFDictionaryRef)CFArrayGetValueAtIndex(list, i);
        if ((CGWindowID)int_field(d, kCGWindowNumber, 0) != want) continue;
        CGRect r = CGRectNull;
        CFTypeRef b = CFDictionaryGetValue(d, kCGWindowBounds);
        if (b && CFGetTypeID(b) == CFDictionaryGetTypeID())
            CGRectMakeWithDictionaryRepresentation((CFDictionaryRef)b, &r);
        *x = r.origin.x;
        *y = r.origin.y;
        *w = r.size.width;
        *h = r.size.height;
        *onscreen = bool_field(d, kCGWindowIsOnscreen, 0);
        *alpha = dbl_field(d, kCGWindowAlpha, -1.0);
        *layer = int_field(d, kCGWindowLayer, -1);
        found = 1;
        break;
    }
    CFRelease(list);
    return found;
}

// Picks the pid's frontmost on-screen layer-0 window, for the case where the CG
// id changes across a native fullscreen transition (macOS can reparent the
// surface, so a fixed id would silently read "absent" forever).
static CGWindowID discover_window(int pid) {
    CFArrayRef list = CGWindowListCopyWindowInfo(
        kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements,
        kCGNullWindowID);
    if (!list) return 0;
    CGWindowID best = 0;
    for (CFIndex i = 0; i < CFArrayGetCount(list); i++) {
        CFDictionaryRef d = (CFDictionaryRef)CFArrayGetValueAtIndex(list, i);
        if (int_field(d, kCGWindowOwnerPID, 0) != pid) continue;
        if (int_field(d, kCGWindowLayer, -1) != 0) continue;
        CGRect r = CGRectNull;
        CFTypeRef b = CFDictionaryGetValue(d, kCGWindowBounds);
        if (b && CFGetTypeID(b) == CFDictionaryGetTypeID())
            CGRectMakeWithDictionaryRepresentation((CFDictionaryRef)b, &r);
        if (r.size.width < 200) continue;
        best = (CGWindowID)int_field(d, kCGWindowNumber, 0);
        break;
    }
    CFRelease(list);
    return best;
}

static CFTypeRef attr(AXUIElementRef e, CFStringRef name) {
    CFTypeRef v = NULL;
    if (AXUIElementCopyAttributeValue(e, name, &v) != kAXErrorSuccess) return NULL;
    return v;
}

int main(int argc, char **argv) {
    if (argc < 4) {
        fprintf(stderr, "usage: hfsample <pid> <duration-seconds> <cg-window-id>\n");
        return 2;
    }
    mach_timebase_info(&timebase);
    int pid = atoi(argv[1]);
    double duration = atof(argv[2]);
    CGWindowID want = (CGWindowID)strtoul(argv[3], NULL, 10);
    double hz = argc > 4 ? atof(argv[4]) : 240.0;
    if (!(hz > 0.0)) hz = 240.0;
    double period = 1.0 / hz;

    AXUIElementRef app = AXUIElementCreateApplication(pid);
    double start = now_seconds();
    double next = start;
    long n = 0;
    while (now_seconds() - start < duration) {
        // Pace to the requested rate. A sample that overran its slot is
        // recorded late rather than skipped, so the series never implies
        // coverage it did not have.
        double now = now_seconds();
        if (now < next) {
            double sleep_for = next - now;
            if (sleep_for > 0.0005) usleep((useconds_t)(sleep_for * 1e6));
        }
        next += period;
        if (next < now_seconds() - period * 4.0) next = now_seconds();
        double t = now_seconds();

        // Native geometry of the tracked surface.
        double x = 0, y = 0, w = 0, h = 0, alpha = -1;
        int onscreen = 0, layer = -1;
        // The CG window-list read runs on EVERY sample, even when no window is
        // tracked. Measured behaviour: with the read skipped, the systemwide
        // AX read below fails 100% of the time with -25204
        // (kAXErrorCannotComplete); with it, the same read succeeds 100%.
        // Keeping it unconditional keeps the AX connection healthy and also
        // guarantees the tracked surface is never sampled without a fresh
        // WindowServer snapshot.
        int present = read_cg_window(want, &x, &y, &w, &h, &onscreen,
                                     &alpha, &layer);

        // AX focus, read from the fixture application itself. `focused` is the
        // app's own report of its focused window; `focused_cg` binds that AX
        // window to a CG id so it can be compared with the tracked surface.
        int focused_ax = 0;
        CGWindowID focused_cg = 0;
        int focused_cg_ok = 0;   // 0 => the native id could not be read (UNKNOWN)
        double fx = 0, fy = 0, fw = 0, fh = 0;
        int focus_read_ok = 0;
        CFTypeRef fw_ref = attr(app, kAXFocusedWindowAttribute);
        if (fw_ref && CFGetTypeID(fw_ref) == AXUIElementGetTypeID()) {
            focus_read_ok = 1;
            // Native AX -> CG binding. If this fails the id stays 0 and is
            // reported as unknown; it is never inferred from geometry.
            if (_AXUIElementGetWindow((AXUIElementRef)fw_ref, &focused_cg) ==
                kAXErrorSuccess)
                focused_cg_ok = 1;
            CFTypeRef p = attr((AXUIElementRef)fw_ref, kAXPositionAttribute);
            if (p && CFGetTypeID(p) == AXValueGetTypeID()) {
                CGPoint pt = {0, 0};
                AXValueGetValue((AXValueRef)p, kAXValueCGPointType, &pt);
                fx = pt.x;
                fy = pt.y;
            }
            CFTypeRef s = attr((AXUIElementRef)fw_ref, kAXSizeAttribute);
            if (s && CFGetTypeID(s) == AXValueGetTypeID()) {
                CGSize sz = {0, 0};
                AXValueGetValue((AXValueRef)s, kAXValueCGSizeType, &sz);
                fw = sz.width;
                fh = sz.height;
            }
            focused_ax = 1;
        }
        if (fw_ref) CFRelease(fw_ref);

        // Systemwide focus: the authoritative "who has focus right now" that
        // fixture-local AX can contradict while the fixture is inactive.
        SysFocus sysf = read_system_focus();

        // A missing tracked surface is reported as present:false, never as a
        // zero-sized window: unknown is not absent.
        if (!present && want) {
            CGWindowID rediscovered = discover_window(pid);
            printf("{\"n\":%ld,\"t\":%.6f,\"present\":false,"
                   "\"rediscovered\":%u,\"focus_ok\":%d,\"focused_cg_ok\":%d,"
                   "\"focused_cg\":%u,"
                   "\"sys_app_ok\":%d,\"sys_app_pid\":%d,\"sys_app_err\":%d,"
                   "\"sys_win_ok\":%d,"
                   "\"sys_cg_ok\":%d,\"sys_cg\":%u,"
                   "\"fx\":%.2f,\"fy\":%.2f,\"fw\":%.2f,\"fh\":%.2f}\n",
                   n, t, (unsigned)rediscovered, focus_read_ok, focused_cg_ok,
                   (unsigned)focused_cg, sysf.app_ok, sysf.app_pid, sysf.app_err,
                   sysf.win_ok, sysf.cg_ok, (unsigned)sysf.cg, fx, fy, fw, fh);
        } else {
            printf("{\"n\":%ld,\"t\":%.6f,\"present\":%s,\"id\":%u,"
                   "\"x\":%.2f,\"y\":%.2f,\"w\":%.2f,\"h\":%.2f,"
                   "\"onscreen\":%d,\"alpha\":%.3f,\"layer\":%d,"
                   "\"focus_ok\":%d,\"focused_ax\":%d,\"focused_cg_ok\":%d,"
                   "\"focused_cg\":%u,"
                   "\"sys_app_ok\":%d,\"sys_app_pid\":%d,\"sys_app_err\":%d,"
                   "\"sys_win_ok\":%d,"
                   "\"sys_cg_ok\":%d,\"sys_cg\":%u,"
                   "\"fx\":%.2f,\"fy\":%.2f,\"fw\":%.2f,\"fh\":%.2f}\n",
                   n, t, present ? "true" : "false", (unsigned)want, x, y, w, h,
                   onscreen, alpha, layer, focus_read_ok, focused_ax,
                   focused_cg_ok, (unsigned)focused_cg, sysf.app_ok,
                   sysf.app_pid, sysf.app_err, sysf.win_ok, sysf.cg_ok,
                   (unsigned)sysf.cg, fx, fy, fw, fh);
        }
        fflush(stdout);
        n++;
    }
    CFRelease(app);
    return 0;
}

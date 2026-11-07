// hiddenobs — READ-ONLY native observation probe for the invisible-Space layout
// acceptance run.
//
// This file performs NO window mutation. It never calls
// AXUIElementSetAttributeValue, never performs AXRaise, never activates an
// application, and never issues a Space command. It reads:
//
//   * WindowServer geometry per CG window id (CGWindowListCopyWindowInfo)
//   * AX geometry of a window element retained from before a Space switch
//   * systemwide focus via kAXFocusedApplicationAttribute + kAXFocusedWindowAttribute
//     bound to a native CG id — never inferred from CG front-to-back z-order
//
// build: clang -O2 -o hiddenobs hiddenobs.c \
//          -framework ApplicationServices -framework CoreGraphics -framework CoreFoundation
//
// modes:
//   hiddenobs resolve <pid>
//       Enumerate the application's AX windows and bind each to its real
//       CGWindowID with _AXUIElementGetWindow. This is the positive WID/PID
//       binding: no title matching, no geometry inference, no stale id.
//   hiddenobs cglist [pid]
//       WindowServer rows (all windows; pid filters the owner). pid 0/absent =
//       every window.
//   hiddenobs sample <seconds> <hz> <outfile> <label:pid:wid[:follow]>...
//       Bind each target while it is visible, RETAIN the AX reference, then
//       sample continuously (CG + retained-AX + systemwide focus) so geometry
//       of a window whose Space became invisible is still observed. One JSON
//       object per line on stdout, one per sample.
//
// A missing reading is emitted as null / present:false. It is never collapsed
// into a zero rectangle, a stale value, or an inferred identity.

#include <ApplicationServices/ApplicationServices.h>
#include <CoreFoundation/CoreFoundation.h>
#include <CoreGraphics/CoreGraphics.h>
#include <mach/mach_time.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

// Private API binding an AX window element to its WindowServer/CG window id.
extern AXError _AXUIElementGetWindow(AXUIElementRef element, CGWindowID *identifier);

#define MAX_TARGETS 4

static mach_timebase_info_data_t tb;

static double now_s(void) {
    return (double)mach_absolute_time() * (double)tb.numer / (double)tb.denom / 1e9;
}

static const char *axname(AXError e) {
    switch (e) {
    case kAXErrorSuccess: return "ok";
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

static void json_str(const char *s) {
    if (!s) {
        fputs("null", stdout);
        return;
    }
    fputc('"', stdout);
    for (const unsigned char *p = (const unsigned char *)s; *p; p++) {
        switch (*p) {
        case '"': fputs("\\\"", stdout); break;
        case '\\': fputs("\\\\", stdout); break;
        case '\n': fputs("\\n", stdout); break;
        case '\r': fputs("\\r", stdout); break;
        case '\t': fputs("\\t", stdout); break;
        default:
            if (*p < 0x20) printf("\\u%04x", *p); else fputc(*p, stdout);
        }
    }
    fputc('"', stdout);
}

// All CFNumber reads go through a 64-bit local and are narrowed explicitly:
// reading into a 32-bit slot with kCFNumberSInt64Type writes 8 bytes through a
// 4-byte pointer and corrupts the neighbouring stack slot.
static long long cf_int(CFDictionaryRef d, CFStringRef key, int *present) {
    CFTypeRef v = CFDictionaryGetValue(d, key);
    if (!v || CFGetTypeID(v) != CFNumberGetTypeID()) {
        if (present) *present = 0;
        return 0;
    }
    long long out = 0;
    CFNumberGetValue((CFNumberRef)v, kCFNumberSInt64Type, &out);
    if (present) *present = 1;
    return out;
}

static double cf_double(CFDictionaryRef d, CFStringRef key, int *present) {
    CFTypeRef v = CFDictionaryGetValue(d, key);
    if (!v || CFGetTypeID(v) != CFNumberGetTypeID()) {
        if (present) *present = 0;
        return 0.0;
    }
    double out = 0.0;
    CFNumberGetValue((CFNumberRef)v, kCFNumberDoubleType, &out);
    if (present) *present = 1;
    return out;
}

static int cf_bool(CFDictionaryRef d, CFStringRef key, int *present) {
    CFTypeRef v = CFDictionaryGetValue(d, key);
    if (!v) {
        if (present) *present = 0;
        return 0;
    }
    if (CFGetTypeID(v) == CFBooleanGetTypeID()) {
        if (present) *present = 1;
        return CFBooleanGetValue((CFBooleanRef)v) ? 1 : 0;
    }
    if (CFGetTypeID(v) == CFNumberGetTypeID()) {
        int out = 0;
        CFNumberGetValue((CFNumberRef)v, kCFNumberIntType, &out);
        if (present) *present = 1;
        return out;
    }
    if (present) *present = 0;
    return 0;
}

static const char *cf_string(CFDictionaryRef d, CFStringRef key, char *buf, size_t n) {
    buf[0] = '\0';
    CFTypeRef v = CFDictionaryGetValue(d, key);
    if (!v || CFGetTypeID(v) != CFStringGetTypeID()) return NULL;
    if (!CFStringGetCString((CFStringRef)v, buf, n, kCFStringEncodingUTF8)) return NULL;
    return buf;
}

static CFTypeRef attr(AXUIElementRef e, CFStringRef name) {
    CFTypeRef v = NULL;
    if (AXUIElementCopyAttributeValue(e, name, &v) != kAXErrorSuccess) return NULL;
    return v;
}

typedef struct {
    double x, y, w, h;
    int onscreen;
    int layer;
    double alpha;
} CgGeom;

typedef enum { CG_ABSENT = 0, CG_PRESENT = 1, CG_UNKNOWN_BOUNDS = 2 } CgStatus;

// Reads one dictionary row into `out`. Returns CG_UNKNOWN_BOUNDS when the row
// exists but its bounds could not be decoded: a decoded CGRectNull would print
// `inf` and produce invalid JSON, so an undecodable rectangle is reported as
// unknown rather than as a rectangle.
static CgStatus cg_row_to_geom(CFDictionaryRef d, CgGeom *out) {
    CFTypeRef b = CFDictionaryGetValue(d, kCGWindowBounds);
    CGRect r = CGRectNull;
    if (!b || CFGetTypeID(b) != CFDictionaryGetTypeID() ||
        !CGRectMakeWithDictionaryRepresentation((CFDictionaryRef)b, &r) ||
        !isfinite(r.origin.x) || !isfinite(r.origin.y) || !isfinite(r.size.width) ||
        !isfinite(r.size.height))
        return CG_UNKNOWN_BOUNDS;
    out->x = r.origin.x;
    out->y = r.origin.y;
    out->w = r.size.width;
    out->h = r.size.height;
    out->onscreen = cf_bool(d, kCGWindowIsOnscreen, NULL);
    out->layer = (int)cf_int(d, kCGWindowLayer, NULL);
    out->alpha = cf_double(d, kCGWindowAlpha, NULL);
    return CG_PRESENT;
}

// The pid's frontmost on-screen layer-0 window, for a native fullscreen
// transition that reparents the surface to a new CG id. Reported as a fact
// about the pid's on-screen surface, never substituted for a bound identity.
static CGWindowID discover_window(pid_t pid) {
    CFArrayRef list = CGWindowListCopyWindowInfo(
        kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements, kCGNullWindowID);
    if (!list) return 0;
    CGWindowID best = 0;
    for (CFIndex i = 0; i < CFArrayGetCount(list); i++) {
        CFDictionaryRef d = (CFDictionaryRef)CFArrayGetValueAtIndex(list, i);
        if ((pid_t)cf_int(d, kCGWindowOwnerPID, NULL) != pid) continue;
        if (cf_int(d, kCGWindowLayer, NULL) != 0) continue;
        CgGeom g;
        memset(&g, 0, sizeof g);
        if (cg_row_to_geom(d, &g) != CG_PRESENT) continue;
        if (g.w < 200) continue;
        best = (CGWindowID)cf_int(d, kCGWindowNumber, NULL);
        break;
    }
    CFRelease(list);
    return best;
}

typedef struct {
    int app_ok;
    AXError axwindows_rc;
    int axwindows_count; // -1 = unreadable, never 0-by-assumption
    int wid_matched;
    AXError wid_read_rc;
    AXError bound_rc;
} BindReport;

// Resolve the AX element whose real CGWindowID equals `want`; retain it so it
// outlives the Space switch that removes the window from the app's enumerated
// AXWindows list.
//
// `report` distinguishes the ways this can fail, because "zero windows" and
// "the read failed" are different facts and only one of them is about the app:
//   axwindows_rc   the AXError from kAXWindowsAttribute (0 = ok)
//   axwindows_count  element count, or -1 when the list could not be read at all
//     (never reported as 0 — that would imply an empty enumeration)
//   bound_rc       kAXErrorSuccess only if the WID matched an element
//   wid_matched    whether any element carried this WID
static AXUIElementRef bind_element(pid_t pid, CGWindowID want, BindReport *report) {
    BindReport local;
    memset(&local, 0, sizeof local);
    local.axwindows_rc = kAXErrorFailure;
    local.axwindows_count = -1;
    local.bound_rc = kAXErrorFailure;
    local.app_ok = 0;

    AXUIElementRef app = AXUIElementCreateApplication(pid);
    if (!app) {
        if (report) *report = local;
        return NULL;
    }
    local.app_ok = 1;
    AXUIElementRef found = NULL;
    CFTypeRef wins = NULL;
    AXError rc = AXUIElementCopyAttributeValue(app, kAXWindowsAttribute, &wins);
    local.axwindows_rc = rc;
    if (rc == kAXErrorSuccess && wins && CFGetTypeID(wins) == CFArrayGetTypeID()) {
        CFIndex n = CFArrayGetCount((CFArrayRef)wins);
        local.axwindows_count = (int)n;
        for (CFIndex i = 0; i < n; i++) {
            AXUIElementRef w = (AXUIElementRef)CFArrayGetValueAtIndex((CFArrayRef)wins, i);
            CGWindowID got = 0;
            AXError wid_rc = _AXUIElementGetWindow(w, &got);
            if (wid_rc != kAXErrorSuccess) continue;
            local.wid_read_rc = wid_rc;
            if (got != want) continue;
            found = w;
            CFRetain(found);
            local.wid_matched = 1;
            local.bound_rc = kAXErrorSuccess;
            break;
        }
    } else if (rc == kAXErrorSuccess) {
        // Read succeeded but the attribute was not an array: a real anomaly,
        // reported as an unreadable list rather than an empty one.
        local.axwindows_rc = kAXErrorIllegalArgument;
    }
    if (wins) CFRelease(wins);
    CFRelease(app);
    if (report) *report = local;
    return found;
}

static void emit_bind_report(const BindReport *r) {
    printf("\"app_ok\":%d,\"axwindows_rc\":%d,\"axwindows_rc_name\":", r->app_ok, (int)r->axwindows_rc);
    json_str(axname(r->axwindows_rc));
    printf(",\"axwindows_readable\":%s,\"axwindows_count\":%d,\"wid_matched\":%d,\"wid_read_rc\":%d,\"bound_rc\":%d,\"bound_rc_name\":",
           r->axwindows_rc == kAXErrorSuccess ? "true" : "false", r->axwindows_count, r->wid_matched,
           (int)r->wid_read_rc, (int)r->bound_rc);
    json_str(axname(r->bound_rc));
}

// Read-only geometry of a retained AX element. Returns 0 when both attribute
// reads failed, with the individual AXError codes preserved.
static int ax_geom(AXUIElementRef el, CGPoint *p, CGSize *s, AXError *rp, AXError *rs) {
    *rp = kAXErrorNoValue;
    *rs = kAXErrorNoValue;
    CFTypeRef pv = attr(el, kAXPositionAttribute);
    if (pv) {
        if (CFGetTypeID(pv) == AXValueGetTypeID()) {
            if (AXValueGetValue((AXValueRef)pv, kAXValueCGPointType, p)) *rp = kAXErrorSuccess;
            else *rp = kAXErrorIllegalArgument;
        } else {
            *rp = kAXErrorIllegalArgument;
        }
        CFRelease(pv);
    }
    CFTypeRef sv = attr(el, kAXSizeAttribute);
    if (sv) {
        if (CFGetTypeID(sv) == AXValueGetTypeID()) {
            if (AXValueGetValue((AXValueRef)sv, kAXValueCGSizeType, s)) *rs = kAXErrorSuccess;
            else *rs = kAXErrorIllegalArgument;
        } else {
            *rs = kAXErrorIllegalArgument;
        }
        CFRelease(sv);
    }
    return (*rp == kAXErrorSuccess) || (*rs == kAXErrorSuccess);
}

// Global focus: systemwide AX only. The CG window-list read that follows is a
// separate observation channel and is never used to decide focus identity.
typedef struct {
    int app_ok, app_pid, app_err;
    int win_ok, cg_ok;
    unsigned cg;
} SysFocus;

static SysFocus read_system_focus(void) {
    SysFocus out;
    memset(&out, 0, sizeof out);
    AXUIElementRef sys = AXUIElementCreateSystemWide();
    if (!sys) {
        out.app_err = -1;
        return out;
    }
    CFTypeRef app_ref = NULL;
    AXError app_error = AXUIElementCopyAttributeValue(sys, kAXFocusedApplicationAttribute, &app_ref);
    out.app_err = (int)app_error;
    if (app_error == kAXErrorSuccess && app_ref && CFGetTypeID(app_ref) == AXUIElementGetTypeID()) {
        out.app_ok = 1;
        pid_t pid = 0;
        if (AXUIElementGetPid((AXUIElementRef)app_ref, &pid) == kAXErrorSuccess) out.app_pid = (int)pid;
        CFTypeRef win_ref = NULL;
        if (AXUIElementCopyAttributeValue((AXUIElementRef)app_ref, kAXFocusedWindowAttribute, &win_ref) ==
                kAXErrorSuccess &&
            win_ref && CFGetTypeID(win_ref) == AXUIElementGetTypeID()) {
            out.win_ok = 1;
            CGWindowID cg = 0;
            if (_AXUIElementGetWindow((AXUIElementRef)win_ref, &cg) == kAXErrorSuccess) {
                out.cg_ok = 1;
                out.cg = (unsigned)cg;
            }
            CFRelease(win_ref);
        }
        CFRelease(app_ref);
    }
    CFRelease(sys);
    return out;
}

static void emit_focus(void) {
    SysFocus f = read_system_focus();
    printf("\"sys\":{\"app_ok\":%d,\"app_pid\":%d,\"app_err\":%d,\"win_ok\":%d,\"cg_ok\":%d,\"cg\":%u}",
           f.app_ok, f.app_pid, f.app_err, f.win_ok, f.cg_ok, f.cg);
}

typedef struct {
    char label[32];
    pid_t pid;
    CGWindowID wid;
    int follow;
    AXUIElementRef el;
    BindReport bind;
} Target;

// Phase markers. The caller appends one name per line to the file named by
// HIDDENOBS_MARKERS; each newly appended line is emitted in-stream as a marker
// record carrying the sample index and the sampler's own timestamp. Phase
// boundaries are therefore EXACT and in the same clock as the samples, so no
// wall-clock conversion or post-hoc segmentation is needed.
static FILE *markers = NULL;

static void markers_open(void) {
    const char *p = getenv("HIDDENOBS_MARKERS");
    if (p && *p) markers = fopen(p, "r");
}

// clearerr lets a read retry see data appended after the previous EOF.
static void markers_emit(long n, double t) {
    if (!markers) return;
    char line[128];
    for (;;) {
        if (!fgets(line, sizeof line, markers)) {
            clearerr(markers);
            break;
        }
        size_t len = strlen(line);
        while (len && (line[len - 1] == '\n' || line[len - 1] == '\r')) line[--len] = '\0';
        if (!len) continue;
        printf("{\"kind\":\"marker\",\"name\":");
        json_str(line);
        printf(",\"n\":%ld,\"t\":%.6f}\n", n, t);
        fflush(stdout);
    }
}

// One WindowServer list copy per sample, then every target is looked up inside
// it. Copying the full list once per target per sample was pure overhead and
// cost sample rate through the exit animation.
static void cg_snapshot(const Target *targets, int nt, CgStatus *status, CgGeom *out) {
    for (int i = 0; i < nt; i++) status[i] = CG_ABSENT;
    CFArrayRef list = CGWindowListCopyWindowInfo(
        kCGWindowListOptionAll | kCGWindowListExcludeDesktopElements, kCGNullWindowID);
    if (!list) {
        for (int i = 0; i < nt; i++) status[i] = CG_UNKNOWN_BOUNDS;
        return;
    }
    CFIndex n = CFArrayGetCount(list);
    int remaining = nt;
    for (CFIndex i = 0; i < n && remaining > 0; i++) {
        CFDictionaryRef d = (CFDictionaryRef)CFArrayGetValueAtIndex(list, i);
        CGWindowID wid = (CGWindowID)cf_int(d, kCGWindowNumber, NULL);
        for (int k = 0; k < nt; k++) {
            if (status[k] != CG_ABSENT || targets[k].wid != wid) continue;
            status[k] = cg_row_to_geom(d, &out[k]);
            remaining--;
            break;
        }
    }
    CFRelease(list);
}

static int cmd_resolve(pid_t pid) {
    AXUIElementRef app = AXUIElementCreateApplication(pid);
    if (!app) {
        printf("{\"ok\":false,\"error\":\"AXUIElementCreateApplication failed\"}\n");
        return 2;
    }
    CFTypeRef wins = NULL;
    AXError rc = AXUIElementCopyAttributeValue(app, kAXWindowsAttribute, &wins);
    int readable = (rc == kAXErrorSuccess && wins && CFGetTypeID(wins) == CFArrayGetTypeID());
    CFIndex n = readable ? CFArrayGetCount((CFArrayRef)wins) : 0;
    // `axwindows_count` is -1 when the list could NOT be read. Reporting 0 there
    // would claim an empty enumeration, which is a different fact.
    printf("{\"ok\":true,\"pid\":%d,\"axwindows_rc\":%d,\"axwindows_rc_name\":", (int)pid, (int)rc);
    json_str(axname(rc));
    printf(",\"axwindows_readable\":%s,\"axwindows_count\":%d,\"windows\":[",
           readable ? "true" : "false", readable ? (int)n : -1);
    int first = 1;
    for (CFIndex i = 0; i < n; i++) {
        AXUIElementRef w = (AXUIElementRef)CFArrayGetValueAtIndex((CFArrayRef)wins, i);
        CGWindowID wid = 0;
        AXError wid_rc = _AXUIElementGetWindow(w, &wid);
        int bound = (wid_rc == kAXErrorSuccess);
        printf("%s{", first ? "" : ",");
        if (bound)
            printf("\"wid\":%u", (unsigned)wid);
        else
            printf("\"wid\":null");
        printf(",\"bound\":%s,\"wid_read_rc\":%d,\"wid_read_rc_name\":", bound ? "true" : "false", (int)wid_rc);
        json_str(axname(wid_rc));
        first = 0;
        printf(",\"title\":");
        char title[512];
        const char *t = NULL;
        CFTypeRef tv = attr(w, kAXTitleAttribute);
        if (tv) {
            if (CFGetTypeID(tv) == CFStringGetTypeID() &&
                CFStringGetCString((CFStringRef)tv, title, sizeof title, kCFStringEncodingUTF8))
                t = title;
            CFRelease(tv);
        }
        json_str(t);
        CGPoint p = {0, 0};
        CGSize s = {0, 0};
        AXError rp, rs;
        int any = ax_geom(w, &p, &s, &rp, &rs);
        printf(",\"ax\":");
        if (any)
            printf("{\"x\":%.1f,\"y\":%.1f,\"w\":%.1f,\"h\":%.1f,\"position_rc\":\"%s\",\"size_rc\":\"%s\"}",
                   p.x, p.y, s.width, s.height, axname(rp), axname(rs));
        else
            printf("null");
        printf(",\"position_rc\":");
        json_str(axname(rp));
        printf(",\"size_rc\":");
        json_str(axname(rs));
        printf("}");
    }
    printf("]}\n");
    if (wins) CFRelease(wins);
    CFRelease(app);
    return 0;
}

static int cmd_cglist(pid_t filter) {
    CFArrayRef list = CGWindowListCopyWindowInfo(
        kCGWindowListOptionAll | kCGWindowListExcludeDesktopElements, kCGNullWindowID);
    if (!list) {
        printf("{\"ok\":false,\"error\":\"CGWindowListCopyWindowInfo failed\",\"windows\":[]}\n");
        return 2;
    }
    printf("{\"ok\":true,\"windows\":[");
    int first = 1;
    for (CFIndex i = 0; i < CFArrayGetCount(list); i++) {
        CFDictionaryRef d = (CFDictionaryRef)CFArrayGetValueAtIndex(list, i);
        long long pid = cf_int(d, kCGWindowOwnerPID, NULL);
        if (filter > 0 && (pid_t)pid != filter) continue;
        char owner[256], name[256];
        const char *o = cf_string(d, kCGWindowOwnerName, owner, sizeof owner);
        const char *nm = cf_string(d, kCGWindowName, name, sizeof name);
        CgGeom g;
        memset(&g, 0, sizeof g);
        CgStatus status = cg_row_to_geom(d, &g);
        printf("%s{\"id\":%lld,\"pid\":%lld,\"owner\":", first ? "" : ",", cf_int(d, kCGWindowNumber, NULL), pid);
        json_str(o);
        printf(",\"name\":");
        json_str(nm);
        printf(",\"bounds_ok\":%s", status == CG_PRESENT ? "true" : "false");
        if (status == CG_PRESENT)
            printf(",\"onscreen\":%d,\"layer\":%d,\"alpha\":%.3f,\"x\":%.1f,\"y\":%.1f,\"w\":%.1f,\"h\":%.1f}",
                   g.onscreen, g.layer, g.alpha, g.x, g.y, g.w, g.h);
        else
            printf(",\"onscreen\":null,\"layer\":null,\"alpha\":null,\"x\":null,\"y\":null,\"w\":null,\"h\":null}");
        first = 0;
    }
    printf("]}\n");
    CFRelease(list);
    return 0;
}

static int cmd_sample(double seconds, double hz, const char *out_path, Target *targets, int nt) {
    if (targets == NULL || nt <= 0) {
        fprintf(stderr, "sample requires at least one target\n");
        return 2;
    }
    double period = 1.0 / hz;

    // Bind every target while it is still resolvable (Space visible).
    printf("{\"kind\":\"meta\",\"t\":%.6f,\"ax_trusted\":%s,\"seconds\":%.2f,\"hz\":%.2f,\"out\":",
           now_s(), AXIsProcessTrusted() ? "true" : "false", seconds, hz);
    json_str(out_path);
    printf(",\"targets\":[");
    for (int i = 0; i < nt; i++) {
        targets[i].el = bind_element(targets[i].pid, targets[i].wid, &targets[i].bind);
        printf("%s{\"label\":", i ? "," : "");
        json_str(targets[i].label);
        printf(",\"pid\":%d,\"wid\":%u,\"follow\":%s,", (int)targets[i].pid, (unsigned)targets[i].wid,
               targets[i].follow ? "true" : "false");
        emit_bind_report(&targets[i].bind);
        printf(",\"bound\":%s}", targets[i].el ? "true" : "false");
    }
    printf("]}\n");
    fflush(stdout);
    for (int i = 0; i < nt; i++) {
        if (!targets[i].el) {
            fprintf(stderr,
                    "target %s: could not bind AX element to WID %u "
                    "(axwindows_rc=%d count=%d wid_matched=%d)\n",
                    targets[i].label, (unsigned)targets[i].wid, (int)targets[i].bind.axwindows_rc,
                    targets[i].bind.axwindows_count, targets[i].bind.wid_matched);
        }
    }

    double start = now_s();
    double next = start;
    long n = 0;
    markers_open();
    while (now_s() - start < seconds) {
        double now = now_s();
        if (now < next) {
            double sleep_for = next - now;
            if (sleep_for > 0.0005) usleep((useconds_t)(sleep_for * 1e6));
        }
        next += period;
        if (next < now_s() - period * 4.0) next = now_s();
        double t = now_s() - start;
        markers_emit(n, t);

        // The WindowServer read runs on EVERY sample, unconditionally. Measured
        // earlier: with the per-sample CG read skipped, the systemwide AX read
        // failed 100% of the time with -25204 (kAXErrorCannotComplete); with it,
        // the same read succeeded 100%. It also guarantees no target is sampled
        // without a fresh WindowServer snapshot. It never decides identity.
        printf("{\"kind\":\"sample\",\"n\":%ld,\"t\":%.6f,\"targets\":[", n, t);
        static CgStatus cg_status[MAX_TARGETS];
        static CgGeom geoms[MAX_TARGETS];
        cg_snapshot(targets, nt, cg_status, geoms);
        for (int i = 0; i < nt; i++) {
            CgGeom g = geoms[i];
            printf("%s{\"label\":", i ? "," : "");
            json_str(targets[i].label);
            printf(",\"pid\":%d,\"wid\":%u,\"present\":%s,\"bounds_ok\":%s", (int)targets[i].pid,
                   (unsigned)targets[i].wid, cg_status[i] != CG_ABSENT ? "true" : "false",
                   cg_status[i] == CG_PRESENT ? "true" : "false");
            if (cg_status[i] == CG_PRESENT)
                printf(",\"cg\":{\"x\":%.1f,\"y\":%.1f,\"w\":%.1f,\"h\":%.1f,\"onscreen\":%d,\"alpha\":%.3f,\"layer\":%d}",
                       g.x, g.y, g.w, g.h, g.onscreen, g.alpha, g.layer);
            else
                // `observed_native_id` is a SEPARATE fact about the pid's
                // on-screen surface. It is never substituted for the bound
                // target's identity and never rebinds the tracked WID.
                printf(",\"cg\":null,\"observed_native_id\":%u",
                       targets[i].follow ? (unsigned)discover_window(targets[i].pid) : 0u);
            if (targets[i].el) {
                CGPoint p = {0, 0};
                CGSize s = {0, 0};
                AXError rp, rs;
                int any = ax_geom(targets[i].el, &p, &s, &rp, &rs);
                if (any)
                    printf(",\"ax\":{\"x\":%.1f,\"y\":%.1f,\"w\":%.1f,\"h\":%.1f,\"position_rc\":\"%s\",\"size_rc\":\"%s\"}",
                           p.x, p.y, s.width, s.height, axname(rp), axname(rs));
                else
                    printf(",\"ax\":null,\"position_rc\":\"%s\",\"size_rc\":\"%s\"", axname(rp), axname(rs));
            } else {
                printf(",\"ax\":null,\"ax_unbound\":true");
            }
            printf("}");
        }
        printf("],");
        emit_focus();
        printf("}\n");
        fflush(stdout);
        n++;
    }
    for (int i = 0; i < nt; i++)
        if (targets[i].el) CFRelease(targets[i].el);
    fprintf(stderr, "hiddenobs: %ld samples in %.2fs (requested %.0f Hz)\n", n, now_s() - start, hz);
    return 0;
}

// Parse "label:pid:wid[:follow]". Labels never contain ':'.
static int parse_target(const char *spec, Target *out) {
    char buf[256];
    if (strlen(spec) >= sizeof buf) return -1;
    strcpy(buf, spec);
    char *save = NULL;
    char *label = strtok_r(buf, ":", &save);
    char *pid = strtok_r(NULL, ":", &save);
    char *wid = strtok_r(NULL, ":", &save);
    char *follow = strtok_r(NULL, ":", &save);
    if (!label || !pid || !wid) return -1;
    if (strlen(label) >= sizeof out->label) return -1;
    strcpy(out->label, label);
    out->pid = (pid_t)atoi(pid);
    out->wid = (CGWindowID)strtoul(wid, NULL, 10);
    out->follow = follow && strcmp(follow, "follow") == 0;
    out->el = NULL;
    memset(&out->bind, 0, sizeof out->bind);
    out->bind.axwindows_rc = kAXErrorFailure;
    out->bind.axwindows_count = -1;
    out->bind.bound_rc = kAXErrorFailure;
    return 0;
}

int main(int argc, char **argv) {
    mach_timebase_info(&tb);
    if (argc < 2) {
        fprintf(stderr,
                "usage: hiddenobs trust\n"
                "       hiddenobs resolve <pid>\n"
                "       hiddenobs cglist [pid]\n"
                "       hiddenobs sample <seconds> <hz> <outfile> <label:pid:wid[:follow]>...\n");
        return 2;
    }
    if (strcmp(argv[1], "trust") == 0) {
        printf("{\"ax_trusted\":%s}\n", AXIsProcessTrusted() ? "true" : "false");
        return 0;
    }
    if (strcmp(argv[1], "resolve") == 0) return cmd_resolve((pid_t)atoi(argv[2]));
    if (strcmp(argv[1], "cglist") == 0) return cmd_cglist(argc > 2 ? (pid_t)atoi(argv[2]) : 0);
    if (strcmp(argv[1], "sample") == 0) {
        if (argc < 6) {
            fprintf(stderr, "sample needs <seconds> <hz> <outfile> and at least one target\n");
            return 2;
        }
        double seconds = atof(argv[2]);
        double hz = atof(argv[3]);
        if (!(seconds > 0.0)) seconds = 10.0;
        if (seconds > 180.0) seconds = 180.0;
        if (!(hz > 0.0)) hz = 120.0;
        if (hz > 240.0) hz = 240.0;
        Target targets[MAX_TARGETS];
        int nt = 0;
        for (int i = 5; i < argc && nt < MAX_TARGETS; i++) {
            if (parse_target(argv[i], &targets[nt]) != 0) {
                fprintf(stderr, "bad target spec: %s\n", argv[i]);
                return 2;
            }
            nt++;
        }
        return cmd_sample(seconds, hz, argv[4], targets, nt);
    }
    fprintf(stderr, "unknown mode: %s\n", argv[1]);
    return 2;
}

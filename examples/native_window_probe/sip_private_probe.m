// SIP-on private read probe for docs/research/sip-on-private-api-2026-09-17.md.
//
// Read-only against foreign windows: the probe never writes geometry, ordering,
// alpha, shadow, tags or Space membership of a window it did not create itself.
// The only mutations are (a) the probe's own NSWindow (miniaturize / move /
// orderOut / min+max size) and (b) the `host` child window used as a
// "foreign" target for the order/move permission checks — that window belongs
// to a second probe process, never to a real user application.
//
// Build:
//   clang -fobjc-arc -framework Cocoa -framework CoreGraphics \
//     -o /tmp/sip_private_probe sip_private_probe.m
//
// Modes:
//   symbols               dlsym presence table for the private symbols in question
//   read [pid|all]        per-window read of the iterator getters + SLSGetWindowBounds
//   own                   own-window state matrix (normal / resized / minimized / offscreen / ordered out)
//   host <seconds>        create a window, print "HOST_WID <id>", run the run loop
//   drift <seconds>       window that reports its own AppKit frame every 400ms,
//                         for measuring what an external nudge actually did
//   foreign <wid>         caller side of the foreign-window order/move permission test

#import <Cocoa/Cocoa.h>
#import <CoreGraphics/CoreGraphics.h>
#import <ApplicationServices/ApplicationServices.h>
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef int CGError_t;
typedef int CID_t;

static CID_t (*p_SLSMainConnectionID)(void);
static CGRect (*p_SLSWindowIteratorGetBounds)(CFTypeRef);
static CGRect (*p_SLSWindowIteratorGetFrameBounds)(CFTypeRef);
static CGRect (*p_SLSWindowIteratorGetScreenRect)(CFTypeRef);
static CGError_t (*p_SLSWindowIteratorGetConstraints)(CFTypeRef, CGSize *, CGSize *, CGSize *);
static CGError_t (*p_SLSPackagesGetWindowConstraints)(CID_t, uint32_t, CGSize *, CGSize *, CGSize *);
static CGError_t (*p_CGSGetWindowBounds)(CID_t, uint32_t, CGRect *);
static CGError_t (*p_SLSGetWindowBounds)(CID_t, uint32_t, CGRect *);
static CGError_t (*p_SLSGetWindowLevel)(CID_t, uint32_t, int *);
static CGError_t (*p_SLSGetWindowOwner)(CID_t, uint32_t, int *);
static CFArrayRef (*p_SLSCopyManagedDisplaySpaces)(CID_t);
static CFArrayRef (*p_SLSCopyWindowsWithOptionsAndTags)(CID_t, uint32_t, CFArrayRef, uint32_t, int64_t *, int64_t *);
static CGError_t (*p_SLSRequestNotificationsForWindows)(CID_t, const uint32_t *, int);
static CGError_t (*p_SLSRegisterConnectionNotifyProc)(CID_t, void *, uint32_t, void *);
static CGError_t (*p_SLSGetWindowAlpha)(CID_t, uint32_t, float *);
static int (*p_SLSWindowIteratorGetLevel)(CFTypeRef);
static float (*p_SLSWindowIteratorGetAlpha)(CFTypeRef);
static int (*p_SLSWindowIteratorGetOwner)(CFTypeRef);
static int (*p_SLSWindowIteratorGetPID)(CFTypeRef);
static CGRect (*p_SLSWindowIteratorGetLastNonEmptyFrameBounds)(CFTypeRef);
static CFTypeRef (*p_SLSWindowQueryWindows)(CID_t, CFArrayRef, int);
static CFTypeRef (*p_SLSWindowQueryResultCopyWindows)(CFTypeRef);
static bool (*p_SLSWindowIteratorAdvance)(CFTypeRef);
static uint32_t (*p_SLSWindowIteratorGetWindowID)(CFTypeRef);
static CFArrayRef (*p_SLSCopySpacesForWindows)(CID_t, uint32_t, CFArrayRef);
static CFStringRef (*p_SLSCopyManagedDisplayForWindow)(CID_t, uint32_t);
static CFStringRef (*p_SLSCopyBestManagedDisplayForRect)(CID_t, CGRect);
static CGError_t (*p_SLSOrderWindow)(CID_t, uint32_t, int, uint32_t);
static CGError_t (*p_SLSMoveWindow)(CID_t, uint32_t, CGPoint *);
static CFArrayRef (*p_SLSWindowIteratorCopySpaces)(CFTypeRef);
static CFArrayRef (*p_SLSWindowIteratorCopyTitle)(CFTypeRef);
static CFArrayRef (*p_SLSWindowIteratorCopyAttachedWindows)(CFTypeRef);

static void *sym(const char *name) {
    void *p = dlsym(RTLD_DEFAULT, name);
    if (!p) {
        static void *skylight;
        if (!skylight) {
            skylight = dlopen("/System/Library/PrivateFrameworks/SkyLight.framework/SkyLight",
                              RTLD_NOW | RTLD_GLOBAL);
        }
        p = dlsym(RTLD_DEFAULT, name);
    }
    return p;
}

static const char *names[] = {
    "SLSMainConnectionID",
    "SLSWindowIteratorGetBounds",
    "SLSWindowIteratorGetFrameBounds",
    "SLSWindowIteratorGetLastNonEmptyFrameBounds",
    "SLSWindowIteratorGetScreenRect",
    "SLSWindowIteratorGetConstraints",
    "SLSPackagesGetWindowConstraints",
    "SLSGetWindowBounds",
    "CGSGetWindowBounds",
    "SLSGetWindowLevel",
    "SLSGetWindowAlpha",
    "SLSGetWindowSubLevel",
    "SLSWindowIteratorGetLevel",
    "SLSWindowIteratorGetAlpha",
    "SLSWindowIteratorGetCornerRadii",
    "SLSWindowIteratorGetResolvedCornerRadii",
    "SLSWindowIteratorGetCornerMaskFlags",
    "SLSWindowIteratorGetOwner",
    "SLSWindowIteratorGetPID",
    "SLSWindowIteratorGetPSN",
    "SLSWindowIteratorGetMatchingSpaceID",
    "SLSWindowIteratorCopySpaces",
    "SLSWindowIteratorCopyTitle",
    "SLSWindowIteratorCopyAttachedWindows",
    "SLSCopySpacesForWindows",
    "SLSCopyManagedDisplayForWindow",
    "SLSCopyBestManagedDisplayForRect",
    "SLSMoveWindow",
    "SLSMoveWindowWithGroup",
    "SLSOrderWindow",
    "SLSSetWindowLevel",
    "SLSSetWindowSubLevel",
    "SLSSetWindowAlpha",
    "SLSSetWindowShadowParameters",
    "SLSSetWindowTags",
    "SLSRegisterConnectionNotifyProc",
    "SLSRemoveConnectionNotifyProc",
    "SLSRequestNotificationsForWindows",
    "_AXUIElementGetWindow",
    "_AXUIElementCreateWithRemoteToken",
    NULL,
};

// ---------------------------------------------------------------- bindings

static void bind_symbols(void) {
    p_SLSMainConnectionID = sym("SLSMainConnectionID");
    p_SLSWindowIteratorGetBounds = sym("SLSWindowIteratorGetBounds");
    p_SLSWindowIteratorGetFrameBounds = sym("SLSWindowIteratorGetFrameBounds");
    p_SLSWindowIteratorGetScreenRect = sym("SLSWindowIteratorGetScreenRect");
    p_SLSWindowIteratorGetLastNonEmptyFrameBounds = sym("SLSWindowIteratorGetLastNonEmptyFrameBounds");
    p_SLSWindowIteratorGetConstraints = sym("SLSWindowIteratorGetConstraints");
    p_SLSPackagesGetWindowConstraints = sym("SLSPackagesGetWindowConstraints");
    p_SLSGetWindowBounds = sym("SLSGetWindowBounds");
    p_CGSGetWindowBounds = sym("CGSGetWindowBounds");
    p_SLSGetWindowLevel = sym("SLSGetWindowLevel");
    p_SLSGetWindowOwner = sym("SLSGetWindowOwner");
    p_SLSCopyManagedDisplaySpaces = sym("SLSCopyManagedDisplaySpaces");
    p_SLSCopyWindowsWithOptionsAndTags = sym("SLSCopyWindowsWithOptionsAndTags");
    p_SLSRequestNotificationsForWindows = sym("SLSRequestNotificationsForWindows");
    p_SLSRegisterConnectionNotifyProc = sym("SLSRegisterConnectionNotifyProc");
    p_SLSGetWindowAlpha = sym("SLSGetWindowAlpha");
    p_SLSWindowIteratorGetLevel = sym("SLSWindowIteratorGetLevel");
    p_SLSWindowIteratorGetAlpha = (float (*)(CFTypeRef))sym("SLSWindowIteratorGetAlpha");
    p_SLSWindowIteratorGetOwner = sym("SLSWindowIteratorGetOwner");
    p_SLSWindowIteratorGetPID = sym("SLSWindowIteratorGetPID");
    p_SLSWindowQueryWindows = sym("SLSWindowQueryWindows");
    p_SLSWindowQueryResultCopyWindows = sym("SLSWindowQueryResultCopyWindows");
    p_SLSWindowIteratorAdvance = sym("SLSWindowIteratorAdvance");
    p_SLSWindowIteratorGetWindowID = sym("SLSWindowIteratorGetWindowID");
    p_SLSCopySpacesForWindows = sym("SLSCopySpacesForWindows");
    p_SLSCopyManagedDisplayForWindow = sym("SLSCopyManagedDisplayForWindow");
    p_SLSCopyBestManagedDisplayForRect = sym("SLSCopyBestManagedDisplayForRect");
    p_SLSOrderWindow = sym("SLSOrderWindow");
    p_SLSMoveWindow = sym("SLSMoveWindow");
    p_SLSWindowIteratorCopySpaces = sym("SLSWindowIteratorCopySpaces");
    p_SLSWindowIteratorCopyTitle = sym("SLSWindowIteratorCopyTitle");
    p_SLSWindowIteratorCopyAttachedWindows = sym("SLSWindowIteratorCopyAttachedWindows");
}

// ---------------------------------------------------------------- helpers

static NSArray<NSDictionary *> *all_windows(void) {
    return CFBridgingRelease(CGWindowListCopyWindowInfo(
        kCGWindowListOptionAll | kCGWindowListExcludeDesktopElements, kCGNullWindowID));
}

static NSString *owner_name(NSDictionary *w) {
    return w[(id)kCGWindowOwnerName] ?: @"?";
}

static CGRect cg_bounds(NSDictionary *w) {
    CGRect r;
    CGRectMakeWithDictionaryRepresentation((__bridge CFDictionaryRef)w[(id)kCGWindowBounds], &r);
    return r;
}

static NSString *rect_str(CGRect r) {
    return [NSString stringWithFormat:@"(%.1f,%.1f %.1fx%.1f)", r.origin.x, r.origin.y, r.size.width,
                                     r.size.height];
}

static NSString *space_list(CID_t cid, uint32_t wid) {
    if (!p_SLSCopySpacesForWindows) return @"nosym";
    CFNumberRef num = CFNumberCreate(NULL, kCFNumberSInt32Type, &wid);
    CFArrayRef win = CFArrayCreate(NULL, (const void **)&num, 1, &kCFTypeArrayCallBacks);
    CFArrayRef spaces = p_SLSCopySpacesForWindows(cid, 0x7, win);
    CFRelease(win);
    CFRelease(num);
    if (!spaces) return @"NULL";
    CFIndex n = CFArrayGetCount(spaces);
    NSMutableString *s = [NSMutableString stringWithFormat:@"%ld[", (long)n];
    for (CFIndex i = 0; i < n; i++) {
        int64_t v = 0;
        CFNumberGetValue(CFArrayGetValueAtIndex(spaces, i), kCFNumberSInt64Type, &v);
        [s appendFormat:@"%lld%@", (long long)v, i + 1 == n ? @"" : @","];
    }
    [s appendString:@"]"];
    CFRelease(spaces);
    return s;
}

static NSString *space_list_selector(CID_t cid, uint32_t wid, uint32_t selector) {
    CFNumberRef num = CFNumberCreate(NULL, kCFNumberSInt32Type, &wid);
    CFArrayRef win = CFArrayCreate(NULL, (const void **)&num, 1, &kCFTypeArrayCallBacks);
    CFArrayRef spaces = p_SLSCopySpacesForWindows(cid, selector, win);
    CFRelease(win);
    CFRelease(num);
    if (!spaces) return @"NULL";
    NSMutableString *s = [NSMutableString stringWithFormat:@"%ld[", (long)CFArrayGetCount(spaces)];
    for (CFIndex i = 0; i < CFArrayGetCount(spaces); i++) {
        int64_t v = 0;
        CFNumberGetValue(CFArrayGetValueAtIndex(spaces, i), kCFNumberSInt64Type, &v);
        [s appendFormat:@"%lld%@", (long long)v, i + 1 == CFArrayGetCount(spaces) ? @"" : @","];
    }
    [s appendString:@"]"];
    CFRelease(spaces);
    return s;
}

typedef struct {
    int present;
    CGRect bounds;
    CGRect frame_bounds;
    CGRect screen_rect;
    CGRect last_nonempty;
    int level;
    float alpha;
    int owner;
    int pid;
    CGError_t c_err;
    CGSize c_min, c_max, c_cur;
    CGError_t pk_err;
    CGSize pk_min, pk_max, pk_cur;
    CFIndex spaces;
    int64_t it_flag;
} iter_row;

static int query_windows(CID_t cid, const uint32_t *wids, int count, iter_row *out) {
    memset(out, 0, sizeof(iter_row) * (size_t)count);
    CFMutableArrayRef arr = CFArrayCreateMutable(NULL, count, &kCFTypeArrayCallBacks);
    for (int i = 0; i < count; i++) {
        CFNumberRef n = CFNumberCreate(NULL, kCFNumberSInt32Type, &wids[i]);
        CFArrayAppendValue(arr, n);
        CFRelease(n);
    }
    CFTypeRef query = p_SLSWindowQueryWindows(cid, arr, count);
    CFRelease(arr);
    if (!query) return 0;
    CFTypeRef it = p_SLSWindowQueryResultCopyWindows(query);
    int found = 0;
    if (it) {
        while (p_SLSWindowIteratorAdvance(it)) {
            uint32_t wid = p_SLSWindowIteratorGetWindowID(it);
            int idx = -1;
            for (int i = 0; i < count; i++) {
                if (wids[i] == wid) { idx = i; break; }
            }
            if (idx < 0) continue;
            iter_row *r = &out[idx];
            r->present = 1;
            r->bounds = p_SLSWindowIteratorGetBounds ? p_SLSWindowIteratorGetBounds(it) : CGRectNull;
            r->frame_bounds = p_SLSWindowIteratorGetFrameBounds ? p_SLSWindowIteratorGetFrameBounds(it) : CGRectNull;
            r->screen_rect = p_SLSWindowIteratorGetScreenRect ? p_SLSWindowIteratorGetScreenRect(it) : CGRectNull;
            r->last_nonempty =
                p_SLSWindowIteratorGetLastNonEmptyFrameBounds ? p_SLSWindowIteratorGetLastNonEmptyFrameBounds(it) : CGRectNull;
            r->level = p_SLSWindowIteratorGetLevel ? p_SLSWindowIteratorGetLevel(it) : 0;
            if (p_SLSWindowIteratorGetAlpha) r->alpha = p_SLSWindowIteratorGetAlpha(it);
            r->owner = p_SLSWindowIteratorGetOwner ? p_SLSWindowIteratorGetOwner(it) : 0;
            r->pid = p_SLSWindowIteratorGetPID ? p_SLSWindowIteratorGetPID(it) : 0;
            // Sentinel-filled so "wrote zeros" and "did not write" stay distinguishable.
            r->c_min = CGSizeMake(-1, -1);
            r->c_max = CGSizeMake(-1, -1);
            r->c_cur = CGSizeMake(-1, -1);
            if (p_SLSWindowIteratorGetConstraints) {
                r->c_err = p_SLSWindowIteratorGetConstraints(it, &r->c_min, &r->c_max, &r->c_cur);
            } else {
                r->c_err = -9999;
            }
            // The iterator's own dispatch field at +0x30 (read-only introspection).
            r->it_flag = ((const int64_t *)(const void *)it)[0x30 / 8];
            found++;
        }
        CFRelease(it);
    }
    CFRelease(query);
    for (int i = 0; i < count; i++) {
        out[i].pk_min = CGSizeMake(-1, -1);
        out[i].pk_max = CGSizeMake(-1, -1);
        out[i].pk_cur = CGSizeMake(-1, -1);
        if (p_SLSPackagesGetWindowConstraints) {
            out[i].pk_err = p_SLSPackagesGetWindowConstraints(cid, wids[i], &out[i].pk_min, &out[i].pk_max,
                                                              &out[i].pk_cur);
        } else {
            out[i].pk_err = -9999;
        }
    }
    return found;
}

// ---------------------------------------------------------------- modes

static int mode_symbols(void) {
    printf("PROBE os=%s arch=%s\n", [[NSProcessInfo processInfo].operatingSystemVersionString UTF8String],
           "arm64");
    printf("PROBE AXIsProcessTrusted=%d\n", AXIsProcessTrusted());
    printf("ADDR SLSGetWindowBounds=%p CGSGetWindowBounds=%p SLSWindowIteratorGetBounds=%p\n",
           (void *)p_SLSGetWindowBounds, (void *)p_CGSGetWindowBounds, (void *)p_SLSWindowIteratorGetBounds);
    for (int i = 0; names[i]; i++) {
        void *p = sym(names[i]);
        Dl_info di;
        const char *img = (p && dladdr(p, &di) && di.dli_fname) ? di.dli_fname : "-";
        printf("SYMBOL %-46s %-8s %s\n", names[i], p ? "present" : "ABSENT", img);
    }
    return 0;
}

static BOOL in_onscreen_list(uint32_t wid) {
    NSArray<NSDictionary *> *ws = CFBridgingRelease(CGWindowListCopyWindowInfo(
        kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements, kCGNullWindowID));
    for (NSDictionary *w in ws) {
        if ([w[(id)kCGWindowNumber] unsignedIntValue] == wid) return YES;
    }
    return NO;
}

static NSDictionary *cg_info_for(uint32_t wid) {
    CFTypeRef info = CGWindowListCopyWindowInfo(kCGWindowListOptionIncludingWindow, wid);
    NSDictionary *first = info ? [(__bridge NSArray *)info firstObject] : nil;
    if (info) CFRelease(info);
    return first;
}

static void print_row(CID_t cid, uint32_t wid, NSDictionary *ignored, NSString *tag) {
    (void)ignored;
    NSDictionary *cg = cg_info_for(wid);
    iter_row r;
    int found = query_windows(cid, &wid, 1, &r);
    CGRect cgb = cg ? cg_bounds(cg) : CGRectNull;
    double cg_alpha = cg ? [cg[(id)kCGWindowAlpha] doubleValue] : -1;
    int cg_layer = cg ? [cg[(id)kCGWindowLayer] intValue] : -999;
    int cg_on_screen = cg ? [cg[(id)kCGWindowIsOnscreen] boolValue] : 0;
    (void)cg_on_screen;

    CGRect sls = CGRectNull;
    CGError_t sls_err = -9999;
    if (p_SLSGetWindowBounds) sls_err = p_SLSGetWindowBounds(cid, wid, &sls);
    CGRect cgs = CGRectNull;
    CGError_t cgs_err = -9999;
    if (p_CGSGetWindowBounds) cgs_err = p_CGSGetWindowBounds(cid, wid, &cgs);

    int lvl = 0;
    CGError_t lvl_err = -9999;
    if (p_SLSGetWindowLevel) lvl_err = p_SLSGetWindowLevel(cid, wid, &lvl);
    float alpha = 0;
    CGError_t alpha_err = -9999;
    if (p_SLSGetWindowAlpha) alpha_err = p_SLSGetWindowAlpha(cid, wid, &alpha);

    CFStringRef uuid = p_SLSCopyManagedDisplayForWindow ? p_SLSCopyManagedDisplayForWindow(cid, wid) : NULL;
    CFStringRef best = p_SLSCopyBestManagedDisplayForRect ? p_SLSCopyBestManagedDisplayForRect(cid, cgb) : NULL;

    printf("ROW %-10s wid=%-7u pid=%-7d app=%-22s inOnScreenList=%d cgLayer=%d cgAlpha=%.2f cg=%s\n",
           [tag UTF8String],
           wid, cg ? [cg[(id)kCGWindowOwnerPID] intValue] : -1,
           [owner_name(cg ?: @{}) UTF8String], in_onscreen_list(wid), cg_layer, cg_alpha,
           [rect_str(cgb) UTF8String]);
    printf("    iter present=%d bounds=%s frameBounds=%s screenRect=%s lastNonEmpty=%s level=%d alpha=%.3f owner=%d pid=%d\n",
           r.present, [rect_str(r.bounds) UTF8String], [rect_str(r.frame_bounds) UTF8String],
           [rect_str(r.screen_rect) UTF8String], [rect_str(r.last_nonempty) UTF8String], r.level,
           r.alpha, r.owner, r.pid);
    printf("    iterConstraints ret=%d iterFlag(+0x30)=%lld min=%.0fx%.0f max=%.0fx%.0f cur=%.0fx%.0f\n",
           r.c_err, (long long)r.it_flag, r.c_min.width,
           r.c_min.height, r.c_max.width, r.c_max.height, r.c_cur.width, r.c_cur.height);
    printf("    pkgConstraints  err=%d min=%.0fx%.0f max=%.0fx%.0f cur=%.0fx%.0f\n", r.pk_err, r.pk_min.width,
           r.pk_min.height, r.pk_max.width, r.pk_max.height, r.pk_cur.width, r.pk_cur.height);
    printf("    SLSGetWindowBounds err=%d %s | CGSGetWindowBounds err=%d %s\n", sls_err,
           [rect_str(sls) UTF8String], cgs_err, [rect_str(cgs) UTF8String]);
    printf("    SLSGetWindowLevel err=%d level=%d | SLSGetWindowAlpha err=%d alpha=%.3f\n", lvl_err, lvl,
           alpha_err, alpha);
    int owner_cid = 0;
    CGError_t own_err = -9999;
    if (p_SLSGetWindowOwner) own_err = p_SLSGetWindowOwner(cid, wid, &owner_cid);
    CGSize o_min = CGSizeMake(-1, -1), o_max = CGSizeMake(-1, -1), o_cur = CGSizeMake(-1, -1);
    CGError_t o_err = -9999;
    if (p_SLSPackagesGetWindowConstraints && owner_cid) {
        o_err = p_SLSPackagesGetWindowConstraints(owner_cid, wid, &o_min, &o_max, &o_cur);
    }
    printf("    ownerCid=%d (getOwner err=%d) pkgConstraintsWithOwnerCid err=%d min=%.0fx%.0f max=%.0fx%.0f "
           "cur=%.0fx%.0f\n",
           owner_cid, own_err, o_err, o_min.width, o_min.height, o_max.width, o_max.height, o_cur.width,
           o_cur.height);
    // SLSWindowIteratorGetCornerRadii: present only on macOS 26.x (Spool probes it by name).
    {
        void *cr = sym("SLSWindowIteratorGetCornerRadii");
        CFTypeRef out = NULL;
        if (cr) {
            CFTypeRef (*fn)(CFTypeRef) = (CFTypeRef (*)(CFTypeRef))cr;
            CFTypeRef it2 = p_SLSWindowQueryResultCopyWindows(
                p_SLSWindowQueryWindows(cid, ({
                    CFNumberRef n = CFNumberCreate(NULL, kCFNumberSInt32Type, &wid);
                    CFArrayRef a = CFArrayCreate(NULL, (const void **)&n, 1, &kCFTypeArrayCallBacks);
                    CFRelease(n);
                    a;
                }), 1));
            if (it2) {
                if (p_SLSWindowIteratorAdvance(it2)) out = fn(it2);
                CFRelease(it2);
            }
        }
        NSArray *radii = out ? CFBridgingRelease(out) : nil;
        printf("    cornerRadii present=%d count=%ld first=%s\n", cr ? 1 : 0, (long)radii.count,
               radii.count ? [[radii.firstObject description] UTF8String] : "-");
    }
    printf("    spaces(0x7)=%s spaces(0x0)=%s spaces(0x1)=%s managedDisplay=%s bestDisplayForRect=%s\n",
           [space_list(cid, wid) UTF8String],
           p_SLSCopySpacesForWindows ? [space_list_selector(cid, wid, 0x0) UTF8String] : "nosym",
           p_SLSCopySpacesForWindows ? [space_list_selector(cid, wid, 0x1) UTF8String] : "nosym",
           uuid ? "non-null" : "NULL", best ? "non-null" : "NULL");
    if (uuid) CFRelease(uuid);
    if (best) CFRelease(best);
    (void)found;
}

static int mode_read(pid_t only_pid) {
    CID_t cid = p_SLSMainConnectionID();
    printf("PROBE read cid=%d self_pid=%d\n", cid, getpid());
    NSArray<NSDictionary *> *ws = all_windows();
    printf("CGWINDOWCOUNT(all)=%lu\n", (unsigned long)ws.count);
    printf("HEADER wid pid app onscreen layer alpha cgBounds | iterBounds level alpha owner | min max cur | slsGetBounds err | spaces\n");
    int shown = 0;
    for (NSDictionary *w in ws) {
        pid_t pid = [w[(id)kCGWindowOwnerPID] intValue];
        if (only_pid && pid != only_pid) continue;
        if (pid == getpid()) continue;  // own windows are covered by mode `own`
        int layer = [w[(id)kCGWindowLayer] intValue];
        if (only_pid == 0 && layer != 0) continue;  // keep the default listing at the normal level
        uint32_t wid = [w[(id)kCGWindowNumber] unsignedIntValue];
        print_row(cid, wid, w, @"cg");
        shown++;
        if (shown >= 25) break;
    }
    printf("ROWS=%d\n", shown);
    return 0;
}

static void pump(NSTimeInterval seconds) {
    NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:seconds];
    while ([deadline timeIntervalSinceNow] > 0) {
        NSEvent *e = [NSApp nextEventMatchingMask:NSEventMaskAny
                                        untilDate:[NSDate dateWithTimeIntervalSinceNow:0.01]
                                           inMode:NSDefaultRunLoopMode
                                          dequeue:YES];
        if (e) [NSApp sendEvent:e];
        [[NSRunLoop currentRunLoop] runMode:NSDefaultRunLoopMode
                                 beforeDate:[NSDate dateWithTimeIntervalSinceNow:0.01]];
    }
}

static int mode_own(void) {
    CID_t cid = p_SLSMainConnectionID();
    [NSApplication sharedApplication];
    [NSApp setActivationPolicy:NSApplicationActivationPolicyAccessory];
    [NSApp finishLaunching];
    pump(0.3);

    NSRect frame = NSMakeRect(200, 200, 600, 400);
    NSWindow *w = [[NSWindow alloc] initWithContentRect:frame
                                             styleMask:NSWindowStyleMaskTitled | NSWindowStyleMaskResizable
                                               backing:NSBackingStoreBuffered
                                                 defer:NO];
    w.title = @"sip_private_probe";
    w.contentMinSize = NSMakeSize(400, 300);
    w.contentMaxSize = NSMakeSize(900, 700);
    [w setFrame:frame display:YES];
    [w orderFrontRegardless];
    pump(0.6);
    CGWindowID wid = (CGWindowID)w.windowNumber;
    printf("OWN wid=%u pid=%d\n", wid, getpid());
    printf("OWN appkit contentMinSize=%.0fx%.0f contentMaxSize=%.0fx%.0f frame=%s contentRect=%s\n",
           w.contentMinSize.width, w.contentMinSize.height, w.contentMaxSize.width, w.contentMaxSize.height,
           [rect_str(w.frame) UTF8String],
           [NSStringFromRect(NSMakeRect(0, 0, 0, 0)) UTF8String]);
    print_row(cid, wid, nil, @"normal");

    [w setFrame:NSMakeRect(200, 200, 900, 700) display:YES];
    pump(0.8);
    printf("OWN step=at-max requestedFrame=900x700 at=(200,200) appkitFrame=%s content=%.0fx%.0f\n",
           [rect_str(w.frame) UTF8String], w.contentLayoutRect.size.width, w.contentLayoutRect.size.height);
    print_row(cid, wid, nil, @"at-max");

    [w setFrame:NSMakeRect(200, 200, 100, 100) display:YES];
    pump(0.8);
    printf("OWN step=below-min requestedFrame=100x100 appkitFrame=%s\n", [rect_str(w.frame) UTF8String]);
    print_row(cid, wid, nil, @"below-min");

    // Does the constraint triple follow a live change of min/max?
    w.contentMinSize = NSMakeSize(500, 450);
    w.contentMaxSize = NSMakeSize(700, 600);
    [w setFrame:NSMakeRect(200, 200, 600, 400) display:YES];
    pump(0.8);
    printf("OWN step=constraints-changed contentMinSize=500x450 contentMaxSize=700x600 frame=%s\n",
           [rect_str(w.frame) UTF8String]);
    print_row(cid, wid, nil, @"minmax-changed");

    [w setFrame:NSMakeRect(-3000, -3000, 600, 400) display:YES];
    pump(0.8);
    printf("OWN step=offscreen requested=(-3000,-3000 600x400) appkitFrame=%s\n", [rect_str(w.frame) UTF8String]);
    print_row(cid, wid, nil, @"offscreen");

    [w setFrame:NSMakeRect(200, 400, 600, 400) display:YES];
    pump(0.3);
    [w setValue:@YES forKey:@"miniaturized"];  // KVC: works without activation
    pump(2.0);
    printf("OWN step=miniaturized miniaturized=%d visible=%d appkitFrame=%s\n", w.isMiniaturized, w.isVisible,
           [rect_str(w.frame) UTF8String]);
    print_row(cid, wid, nil, @"minimized");

    [w setValue:@NO forKey:@"miniaturized"];
    pump(2.0);
    printf("OWN step=deminiaturized miniaturized=%d\n", w.isMiniaturized);
    print_row(cid, wid, nil, @"deminiaturized");

    [w orderOut:nil];
    pump(1.0);
    printf("OWN step=ordered-out visible=%d\n", w.isVisible);
    print_row(cid, wid, nil, @"ordered-out");

    [w orderFrontRegardless];
    pump(0.5);
    CGError_t o = p_SLSOrderWindow ? p_SLSOrderWindow(cid, wid, 1, 0) : -9999;
    printf("OWN SLSOrderWindow(order=1,rel=0) result=%d\n", o);
    pump(0.5);
    CGRect appkit_before = w.frame;
    CGPoint p = CGPointMake(260, 660);
    CGError_t m = p_SLSMoveWindow ? p_SLSMoveWindow(cid, wid, &p) : -9999;
    pump(0.5);
    CGRect after = CGRectNull;
    if (p_SLSGetWindowBounds) p_SLSGetWindowBounds(cid, wid, &after);
    printf("OWN SLSMoveWindow(%.0f,%.0f) result=%d slsBoundsAfter=%s appkitFrameBefore=%s appkitFrameAfter=%s\n",
           p.x, p.y, m, [rect_str(after) UTF8String], [rect_str(appkit_before) UTF8String],
           [rect_str(w.frame) UTF8String]);
    return 0;
}

// NULL vs empty, and behaviour on ids that name no window.
static int mode_sentinels(void) {
    CID_t cid = p_SLSMainConnectionID();
    uint32_t wids[] = {0, 1, 0xFFFFFFFFu, 999999u};
    for (size_t i = 0; i < sizeof(wids) / sizeof(wids[0]); i++) {
        uint32_t wid = wids[i];
        iter_row r;
        query_windows(cid, &wid, 1, &r);
        CGRect sls = CGRectMake(-1, -1, -1, -1), cgs = CGRectMake(-1, -1, -1, -1);
        CGError_t se = p_SLSGetWindowBounds ? p_SLSGetWindowBounds(cid, wid, &sls) : -9999;
        CGError_t ce = p_CGSGetWindowBounds ? p_CGSGetWindowBounds(cid, wid, &cgs) : -9999;
        int lvl = -1;
        CGError_t le = p_SLSGetWindowLevel ? p_SLSGetWindowLevel(cid, wid, &lvl) : -9999;
        NSString *sp = space_list(cid, wid);
        CFStringRef uuid = p_SLSCopyManagedDisplayForWindow ? p_SLSCopyManagedDisplayForWindow(cid, wid) : NULL;
        NSString *uuid_value = uuid ? [(__bridge NSString *)uuid substringToIndex:MIN(24, [(__bridge NSString *)uuid length])] : @"-";
        CGRect far_rect = CGRectMake(99999, 99999, 10, 10);
        CFStringRef far = p_SLSCopyBestManagedDisplayForRect ? p_SLSCopyBestManagedDisplayForRect(cid, far_rect) : NULL;
        NSString *far_value = far ? [(__bridge NSString *)far substringToIndex:MIN(24, [(__bridge NSString *)far length])] : @"-";
        printf("SENTINEL wid=%-10u iter present=%d bounds=%s | slsBounds err=%d %s | cgsBounds err=%d %s | "
               "level err=%d %d | spaces(0x7)=%s | managedDisplayForWindow=%s (%s) | "
               "bestManagedDisplayForRect(far)=%s (%s)\n",
               wid, r.present, [rect_str(r.bounds) UTF8String], se, [rect_str(sls) UTF8String], ce,
               [rect_str(cgs) UTF8String], le, lvl, [sp UTF8String], uuid ? "non-null" : "NULL",
               [uuid_value UTF8String], far ? "non-null" : "NULL", [far_value UTF8String]);
        if (uuid) CFRelease(uuid);
        if (far) CFRelease(far);
    }
    // A normal on-screen window, then the same window id after it is gone.
    uint32_t live = 0;
    NSArray<NSDictionary *> *ws = all_windows();
    for (NSDictionary *w in ws) {
        if ([w[(id)kCGWindowLayer] intValue] == 0 && [w[(id)kCGWindowIsOnscreen] boolValue]) {
            live = [w[(id)kCGWindowNumber] unsignedIntValue];
            break;
        }
    }
    if (live) {
        printf("SENTINEL live wid=%u spaces(0x7)=%s\n", live, [space_list(cid, live) UTF8String]);
    }
    return 0;
}

// Space topology + which windows each Space lists, including Spaces that are
// not the current one on their display.
static int mode_spaces(void) {
    CID_t cid = p_SLSMainConnectionID();
    if (!p_SLSCopyManagedDisplaySpaces) { printf("SPACES nosym\n"); return 0; }
    CFArrayRef displays = p_SLSCopyManagedDisplaySpaces(cid);
    printf("SPACES displays=%ld\n", displays ? (long)CFArrayGetCount(displays) : -1L);
    if (!displays) return 0;
    for (CFIndex i = 0; i < CFArrayGetCount(displays); i++) {
        NSDictionary *d = (__bridge NSDictionary *)CFArrayGetValueAtIndex(displays, i);
        printf("SPACES display[%ld] keys=%s identifier=%s currentSpace=%s\n", (long)i,
               [[[d allKeys] componentsJoinedByString:@","] UTF8String],
               [[d[@"Display Identifier"] description] UTF8String],
               [[d[@"Current Space"] description] UTF8String]);
        NSArray *spaces = d[@"Spaces"];
        for (NSDictionary *sp in spaces) {
            uint64_t sid = [sp[@"id64"] unsignedLongLongValue];
            int type = [sp[@"type"] intValue];
            CFNumberRef sid_ref = CFNumberCreate(NULL, kCFNumberSInt64Type, &sid);
            CFArrayRef one = CFArrayCreate(NULL, (const void **)&sid_ref, 1, &kCFTypeArrayCallBacks);
            int64_t set_tags = 0, clear_tags = 0;
            CFArrayRef wins = p_SLSCopyWindowsWithOptionsAndTags
                                  ? p_SLSCopyWindowsWithOptionsAndTags(cid, 0, one, 0x7, &set_tags, &clear_tags)
                                  : NULL;
            long n = wins ? (long)CFArrayGetCount(wins) : -1L;
            printf("SPACES   space id=%llu type=%d windows(0x7)=%ld set_tags=0x%llx clear_tags=0x%llx\n",
                   (unsigned long long)sid, type, n, (unsigned long long)set_tags,
                   (unsigned long long)clear_tags);
            if (wins && n > 0) {
                for (CFIndex k = 0; k < MIN(n, 12); k++) {
                    int32_t wid = 0;
                    CFNumberGetValue(CFArrayGetValueAtIndex(wins, k), kCFNumberSInt32Type, &wid);
                    print_row(cid, (uint32_t)wid, nil, @"space-window");
                }
            }
            if (wins) CFRelease(wins);
            CFRelease(one);
            CFRelease(sid_ref);
        }
    }
    CFRelease(displays);
    return 0;
}

// Which WindowServer connection-notification IDs does this OS accept, and does
// SLSRequestNotificationsForWindows accept a foreign window id?
static void noop_notify_cb(uint32_t type, void *data, size_t len, void *ctx, CID_t cid) {
    (void)type; (void)data; (void)len; (void)ctx; (void)cid;
}

static int mode_notify(void) {
    CID_t cid = p_SLSMainConnectionID();
    uint32_t ids[] = {102, 103, 723, 724, 804, 805, 806, 807, 808, 811, 815, 816, 1204, 1308, 1322,
                      1325, 1326, 1327, 1328, 1329, 1333, 1334, 1335, 1336, 1338, 1339, 1340, 1341,
                      1342, 1400, 1401, 1402, 1403, 1404, 1405, 1411, 1412, 1413, 1414, 1415, 1416,
                      1508, 1700, 0xFFFFFFFF};
    printf("NOTIFY cid=%d os_major=%ld\n", cid, (long)[[NSProcessInfo processInfo] operatingSystemVersion].majorVersion);
    for (size_t i = 0; i < sizeof(ids) / sizeof(ids[0]); i++) {
        CGError_t r = p_SLSRegisterConnectionNotifyProc
                          ? p_SLSRegisterConnectionNotifyProc(cid, (void *)noop_notify_cb, ids[i], NULL)
                          : -9999;
        printf("NOTIFY register event=%-10u (0x%08x) result=%d\n", ids[i], ids[i], r);
    }
    return 0;
}

// Does the constraint packet follow the app's declared min/max, and is it
// clamped to the window's current size?
static int mode_width(void) {
    CID_t cid = p_SLSMainConnectionID();
    [NSApplication sharedApplication];
    [NSApp setActivationPolicy:NSApplicationActivationPolicyAccessory];
    [NSApp finishLaunching];
    pump(0.3);
    NSWindow *w = [[NSWindow alloc] initWithContentRect:NSMakeRect(200, 200, 600, 400)
                                             styleMask:NSWindowStyleMaskTitled | NSWindowStyleMaskResizable
                                               backing:NSBackingStoreBuffered
                                                 defer:NO];
    w.title = @"sip_private_probe_width";
    [w orderFrontRegardless];
    pump(0.6);
    CGWindowID wid = (CGWindowID)w.windowNumber;
    printf("WIDTH wid=%u\n", wid);

    typedef struct { const char *label; BOOL set_min; double min_w, min_h; BOOL set_max; double max_w, max_h;
                     double frame_w, frame_h; } step;
    step steps[] = {
        {"baseline 600x400", NO, 0, 0, NO, 0, 0, 600, 400},
        {"contentMin=400x300 frame=600x400", YES, 400, 300, NO, 0, 0, 600, 400},
        {"contentMin=700x300 frame=600x400", YES, 700, 300, NO, 0, 0, 600, 400},
        {"contentMin=400x300 frame=800x400", YES, 400, 300, NO, 0, 0, 800, 400},
        {"contentMax=500x300 frame=800x400", NO, 0, 0, YES, 500, 300, 800, 400},
        {"contentMax=1200x900 frame=800x400", NO, 0, 0, YES, 1200, 900, 800, 400},
        {"minSize=650x350 frame=800x400", NO, 0, 0, NO, 0, 0, 800, 400},
    };
    for (size_t i = 0; i < sizeof(steps) / sizeof(steps[0]); i++) {
        step *st = &steps[i];
        if (st->set_min) w.contentMinSize = NSMakeSize(st->min_w, st->min_h);
        if (st->set_max) w.contentMaxSize = NSMakeSize(st->max_w, st->max_h);
        if (i == 6) w.minSize = NSMakeSize(st->frame_w, st->frame_h);
        [w setFrame:NSMakeRect(200, 200, st->frame_w, st->frame_h) display:YES];
        pump(0.5);
        iter_row r;
        query_windows(cid, &wid, 1, &r);
        CGRect sls = CGRectNull;
        if (p_SLSGetWindowBounds) p_SLSGetWindowBounds(cid, wid, &sls);
        printf("WIDTH %-36s appkitFrame=%s appkitContentMin=%.0fx%.0f contentMax=%.0fx%.0f minSize=%.0fx%.0f "
               "| iter min=%.0fx%.0f max=%.0fx%.0f cur=%.0fx%.0f | slsBounds=%s\n",
               st->label, [rect_str(w.frame) UTF8String], w.contentMinSize.width, w.contentMinSize.height,
               w.contentMaxSize.width, w.contentMaxSize.height, w.minSize.width, w.minSize.height,
               r.c_min.width, r.c_min.height, r.c_max.width, r.c_max.height, r.c_cur.width, r.c_cur.height,
               [rect_str(sls) UTF8String]);
    }
    return 0;
}

/// A window that prints its own frame on a timer, so an external agent (Spool)
/// moving it can be measured against AppKit's ground truth rather than against
/// anything Spool itself reports.
static int mode_drift(double seconds) {
    [NSApplication sharedApplication];
    [NSApp setActivationPolicy:NSApplicationActivationPolicyRegular];
    [NSApp finishLaunching];
    NSWindow *w = [[NSWindow alloc] initWithContentRect:NSMakeRect(300, 300, 500, 320)
                                             styleMask:NSWindowStyleMaskTitled | NSWindowStyleMaskResizable
                                               backing:NSBackingStoreBuffered
                                                 defer:NO];
    w.title = @"spool_probe_drift";
    [w orderFrontRegardless];
    pump(0.6);
    printf("DRIFT_WID %u pid=%d\n", (CGWindowID)w.windowNumber, getpid());
    fflush(stdout);
    double waited = 0;
    while (waited < seconds) {
        pump(0.4);
        waited += 0.4;
        NSRect f = w.frame;
        printf("DRIFT_FRAME %.1f %.1f %.1f %.1f\n", f.origin.x, f.origin.y, f.size.width, f.size.height);
        fflush(stdout);
    }
    printf("DRIFT_DONE\n");
    return 0;
}

static int mode_host(double seconds) {
    [NSApplication sharedApplication];
    [NSApp setActivationPolicy:NSApplicationActivationPolicyAccessory];
    [NSApp finishLaunching];
    NSWindow *w = [[NSWindow alloc] initWithContentRect:NSMakeRect(300, 300, 500, 320)
                                             styleMask:NSWindowStyleMaskTitled | NSWindowStyleMaskResizable
                                               backing:NSBackingStoreBuffered
                                                 defer:NO];
    w.title = @"sip_private_probe_host";
    w.contentMinSize = NSMakeSize(420, 310);
    w.contentMaxSize = NSMakeSize(880, 690);
    [w orderFrontRegardless];
    pump(0.6);
    printf("HOST_WID %u pid=%d contentMinSize=420x310 contentMaxSize=880x690\n",
           (CGWindowID)w.windowNumber, getpid());
    fflush(stdout);
    pump(seconds);
    printf("HOST_DONE\n");
    return 0;
}

static NSArray<NSNumber *> *layer0_order(void) {
    NSArray<NSDictionary *> *ws = CFBridgingRelease(CGWindowListCopyWindowInfo(
        kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements, kCGNullWindowID));
    NSMutableArray *ids = [NSMutableArray array];
    for (NSDictionary *w in ws) {
        if ([w[(id)kCGWindowLayer] intValue] != 0) continue;
        [ids addObject:w[(id)kCGWindowNumber]];
    }
    return ids;
}

static int mode_foreign(uint32_t wid) {
    CID_t cid = p_SLSMainConnectionID();
    printf("FOREIGN probe_pid=%d target_wid=%u\n", getpid(), wid);

    CFTypeRef info = CGWindowListCopyWindowInfo(kCGWindowListOptionIncludingWindow, wid);
    NSDictionary *cg = info ? [(__bridge NSArray *)info firstObject] : nil;
    if (info) CFRelease(info);
    printf("FOREIGN target owner_pid=%d app=%s\n", cg ? [cg[(id)kCGWindowOwnerPID] intValue] : -1,
           [owner_name(cg ?: @{}) UTF8String]);
    print_row(cid, wid, cg, @"host-window");

    NSArray<NSNumber *> *before = layer0_order();
    CGError_t r1 = p_SLSOrderWindow(cid, wid, 1, 0);
    NSArray<NSNumber *> *after = layer0_order();
    printf("FOREIGN SLSOrderWindow(order=1 above, rel=0) result=%d order_changed=%d\n", r1,
           ![before isEqualToArray:after]);
    printf("FOREIGN order_before=%s\n", [[before componentsJoinedByString:@","] UTF8String]);
    printf("FOREIGN order_after =%s\n", [[after componentsJoinedByString:@","] UTF8String]);

    // Remote-token AX element for a foreign window id (Spool src/manager/discovery.rs:569-588).
    if (1) {
        AXUIElementRef (*tok)(CFDataRef) = (AXUIElementRef (*)(CFDataRef))sym("_AXUIElementCreateWithRemoteToken");
        AXError (*getwin)(AXUIElementRef, uint32_t *) = (AXError (*)(AXUIElementRef, uint32_t *))sym("_AXUIElementGetWindow");
        int target_pid = cg ? [cg[(id)kCGWindowOwnerPID] intValue] : -1;
        uint8_t raw[20] = {0};
        memcpy(raw, &target_pid, 4);
        memcpy(raw + 8, "coco", 4);
        uint64_t eid = wid;
        memcpy(raw + 12, &eid, 8);
        CFDataRef data = CFDataCreate(NULL, raw, 20);
        AXUIElementRef el = tok ? tok(data) : NULL;
        uint32_t back = 0;
        AXError ge = (el && getwin) ? getwin(el, &back) : -9999;
        CFTypeRef title = NULL;
        AXError te = -9999;
        if (el) {
            CFStringRef attr = CFStringCreateWithCString(NULL, "AXTitle", kCFStringEncodingUTF8);
            te = AXUIElementCopyAttributeValue(el, attr, &title);
            CFRelease(attr);
        }
        printf("FOREIGN remoteToken(pid=%d,eid=%u) element=%s _AXUIElementGetWindow err=%d wid=%u "
               "AXTitle err=%d value=%s\n",
               target_pid, wid, el ? "non-null" : "NULL", ge, back, te,
               title ? [[(__bridge id)title description] UTF8String] : "-");
        if (title) CFRelease(title);
        if (el) CFRelease(el);
        CFRelease(data);
    }

    CGError_t nf = p_SLSRequestNotificationsForWindows
                       ? p_SLSRequestNotificationsForWindows(cid, &wid, 1)
                       : -9999;
    printf("FOREIGN SLSRequestNotificationsForWindows(count=1) result=%d\n", nf);

    CGRect before_bounds = CGRectNull;
    if (p_SLSGetWindowBounds) p_SLSGetWindowBounds(cid, wid, &before_bounds);
    CGPoint target = CGPointMake(before_bounds.origin.x + 37, before_bounds.origin.y + 29);
    CGError_t mv = p_SLSMoveWindow(cid, wid, &target);
    CGRect after_bounds = CGRectNull;
    if (p_SLSGetWindowBounds) p_SLSGetWindowBounds(cid, wid, &after_bounds);
    printf("FOREIGN SLSMoveWindow(%.0f,%.0f) result=%d before=%s after=%s\n", target.x, target.y, mv,
           [rect_str(before_bounds) UTF8String], [rect_str(after_bounds) UTF8String]);
    // Restore the host window's origin.
    if (!CGRectIsNull(before_bounds)) {
        CGPoint back = before_bounds.origin;
        CGError_t rb = p_SLSMoveWindow(cid, wid, &back);
        CGRect restored = CGRectNull;
        if (p_SLSGetWindowBounds) p_SLSGetWindowBounds(cid, wid, &restored);
        printf("FOREIGN SLSMoveWindow(restore) result=%d restored=%s\n", rb, [rect_str(restored) UTF8String]);
    }
    return 0;
}

int main(int argc, const char **argv) {
    @autoreleasepool {
        bind_symbols();
        const char *mode = argc > 1 ? argv[1] : "symbols";
        if (strcmp(mode, "symbols") == 0) return mode_symbols();
        if (strcmp(mode, "read") == 0) {
            pid_t p = argc > 2 && strcmp(argv[2], "all") != 0 ? (pid_t)atoi(argv[2]) : 0;
            return mode_read(p);
        }
        if (strcmp(mode, "own") == 0) return mode_own();
        if (strcmp(mode, "width") == 0) return mode_width();
        if (strcmp(mode, "notify") == 0) return mode_notify();
        if (strcmp(mode, "sentinels") == 0) return mode_sentinels();
        if (strcmp(mode, "spaces") == 0) return mode_spaces();
        if (strcmp(mode, "host") == 0) return mode_host(argc > 2 ? atof(argv[2]) : 15.0);
        if (strcmp(mode, "drift") == 0) return mode_drift(argc > 2 ? atof(argv[2]) : 15.0);
        if (strcmp(mode, "foreign") == 0) return mode_foreign(argc > 2 ? (uint32_t)strtoul(argv[2], NULL, 10) : 0);
        fprintf(stderr, "unknown mode %s\n", mode);
        return 2;
    }
}

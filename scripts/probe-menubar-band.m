/*
 * Read-only probe of every input that composes a display's menu-bar band.
 *
 * Companion to docs/wayfinding/read-path-consistency/issues/08-menubar-height-source.md
 * (AC-11, the closing precondition) and its evidence record under
 * docs/reviews/evidence/menubar-band-ac11-2026-10-08/. The ticket's layout band
 * and the Bar's drawn band come from one rule, `src/manager/band.rs::
 * menu_band_points`, fed by SLSGetDisplayMenubarHeight, the Cocoa
 * frame-minus-visibleFrame top inset, and the safe-area (Notch) top. This probe
 * prints all three per active display and the composed band, so the reading is
 * recorded once against the same numbers the daemon uses.
 *
 * It answers the AC-11 question no mock can: what SLSGetDisplayMenubarHeight
 * returns on a display that does *not* own the menu bar, and whether the
 * composed band on each screen lands inside the Bar's [18, 64] draw envelope.
 *
 * It is read-only: no daemon, no window manipulation, no Space switch, no focus
 * change, no writes of any kind. Run it from a GUI (Aqua) session:
 *
 *   clang -fobjc-arc -O0 -Wall -framework AppKit -framework CoreGraphics \
 *     -o /tmp/probe-menubar-band scripts/probe-menubar-band.m
 *   /tmp/probe-menubar-band
 *
 * `band` below is `menu_band_points` with no configured override, composed as
 * max(SLS, Cocoa top inset, Notch); `drawn` is that band clamped to [18, 64] by
 * `BarPreferences::for_menu_height`. `split` means the two disagree, which the
 * Bar warns about once — an unexpected `split` is an AC-11 failure.
 *
 * The one cross-check that is not a daemon input: the menu-bar window the
 * WindowServer actually draws on each display (CGWindowList, layer 24). It is
 * printed beside the Cocoa inset because `visibleFrame` is per-process state,
 * and a command-line tool without an NSApplication can read a value that
 * predates a change — on 2026-10-09 this probe reported *no* reservation on an
 * external display that was drawing a 30pt menu bar, while the daemon in the
 * same second read the 31pt that menu bar reserves. When the window is taller
 * than the visibleFrame inset, the probe says so and composes from the window
 * instead, so an AC-11 reading cannot be recorded against a stale input.
 */

#import <AppKit/AppKit.h>
#import <CoreGraphics/CoreGraphics.h>
#import <dlfcn.h>
#import <stdio.h>

typedef CGError (*SLSGetDisplayMenubarHeightFn)(CGDirectDisplayID, uint32_t *);

static double composed_band(double system, double top_inset, double safe_top) {
    // menu_band_points, no override, no unobserved floor.
    double reserved = 0.0;
    if (system > reserved) reserved = system;
    if (top_inset > reserved) reserved = top_inset;
    if (safe_top > reserved) reserved = safe_top;
    double safe_floor = safe_top > 0.0 ? safe_top : 0.0;
    double band = reserved > safe_floor ? reserved : safe_floor;
    return band > 0.0 ? band : 0.0;
}

static double drawn_band(double band) {
    // BarPreferences::for_menu_height.
    if (band < 18.0) return 18.0;
    if (band > 64.0) return 64.0;
    return band;
}

/// The height of the menu-bar window the WindowServer draws with its top edge
/// on `display`, or -1 when this display draws none.
///
/// The bar sits at the display's top edge in Quartz coordinates, so a window
/// whose origin lies inside `CGDisplayBounds` belongs to that display. Both the
/// window bounds and `CGDisplayBounds` are Quartz, so no coordinate flip is
/// involved — unlike the AppKit frame, which is measured from the main
/// display's bottom.
static double menubar_window_height(CGDirectDisplayID display) {
    CGRect frame = CGDisplayBounds(display);
    CFArrayRef list =
        CGWindowListCopyWindowInfo(kCGWindowListOptionOnScreenOnly, kCGNullWindowID);
    NSArray *windows = CFBridgingRelease(list);
    double tallest = -1.0;
    for (NSDictionary *window in windows) {
        NSNumber *layer = window[(id)kCGWindowLayer];
        NSString *name = window[(id)kCGWindowName] ?: @"";
        NSString *owner = window[(id)kCGWindowOwnerName] ?: @"";
        if (layer.integerValue != 24 || ![name containsString:@"Menubar"] ||
            ![owner containsString:@"Window Server"]) {
            continue;
        }
        CGRect bounds;
        if (!CGRectMakeWithDictionaryRepresentation(
                (CFDictionaryRef)window[(id)kCGWindowBounds], &bounds)) {
            continue;
        }
        if (bounds.origin.x < frame.origin.x - 0.5 ||
            bounds.origin.x >= frame.origin.x + frame.size.width - 0.5) {
            continue;
        }
        if (bounds.origin.y < frame.origin.y - 0.5 ||
            bounds.origin.y >= frame.origin.y + frame.size.height - 0.5) {
            continue;
        }
        if (bounds.size.height > tallest) tallest = bounds.size.height;
    }
    return tallest;
}

int main(void) {
    @autoreleasepool {
        void *sky = dlopen(
            "/System/Library/PrivateFrameworks/SkyLight.framework/SkyLight",
            RTLD_LAZY);
        SLSGetDisplayMenubarHeightFn menubar_height = sky
            ? (SLSGetDisplayMenubarHeightFn)dlsym(sky, "SLSGetDisplayMenubarHeight")
            : NULL;
        if (!menubar_height) {
            fprintf(stderr,
                    "warning: SLSGetDisplayMenubarHeight unavailable; "
                    "printing Cocoa observations only\n");
        }

        NSScreen *main_screen = [NSScreen mainScreen];
        NSArray<NSScreen *> *screens = [NSScreen screens];

        for (NSScreen *screen in screens) {
            NSNumber *number =
                [screen deviceDescription][@"NSScreenNumber"];
            CGDirectDisplayID display_id = number.unsignedIntValue;
            NSRect frame = screen.frame;
            NSRect visible = screen.visibleFrame;
            double cocoa_top_inset =
                (frame.origin.y + frame.size.height) -
                (visible.origin.y + visible.size.height);
            double safe_top = screen.safeAreaInsets.top;

            uint32_t sls = 0;
            CGError error = (CGError)-1;
            if (menubar_height) error = menubar_height(display_id, &sls);

            double window_height = menubar_window_height(display_id);
            // The bar window excludes the separator line below it, so a
            // reservation is one point taller than the window: 33 bar -> 34
            // inset on the built-in, 30 -> 31 on the external display.
            double window_inset = window_height >= 0.0 ? window_height + 1.0 : 0.0;
            double top_inset =
                window_inset > cocoa_top_inset ? window_inset : cocoa_top_inset;
            const char *visible_verdict = "consistent";
            if (window_height >= 0.0 && cocoa_top_inset < window_height - 0.5) {
                visible_verdict = "STALE: under-reports the reservation";
            }

            double band = composed_band((double)sls, top_inset, safe_top);
            double drawn = drawn_band(band);
            int split = (drawn - band) > 0.000001 || (band - drawn) > 0.000001;

            printf("\ndisplay_id=%u  name=%s  menu_bar_owner=%s\n",
                   display_id,
                   screen.localizedName.UTF8String ?: "<none>",
                   screen == main_screen ? "yes" : "no");
            printf("  cocoa frame        = {%.1f, %.1f, %.1f, %.1f}\n",
                   frame.origin.x, frame.origin.y,
                   frame.size.width, frame.size.height);
            printf("  cocoa visibleFrame = {%.1f, %.1f, %.1f, %.1f}\n",
                   visible.origin.x, visible.origin.y,
                   visible.size.width, visible.size.height);
            printf("  top_inset  (frame-visible)      = %.1f pt (%s)\n",
                   cocoa_top_inset, visible_verdict);
            if (window_height >= 0.0) {
                printf("  menu-bar window (WindowServer)  = %.1f pt\n",
                       window_height);
            } else {
                printf("  menu-bar window (WindowServer)  = none on this display\n");
            }
            printf("  safe_top   (safeAreaInsets.top) = %.1f pt\n", safe_top);
            if (menubar_height) {
                printf("  sls        (menubar height)     = %u pt  (CGError=%d)\n",
                       sls, (int)error);
            } else {
                printf("  sls        (menubar height)     = unavailable\n");
            }
            printf("  band       (menu_band_points)   = %.1f pt\n", band);
            printf("  drawn      ([18,64] envelope)   = %.1f pt\n", drawn);
            printf("  split                           = %s\n",
                   split ? "YES (Bar would warn)" : "no");
        }
    }
    return 0;
}

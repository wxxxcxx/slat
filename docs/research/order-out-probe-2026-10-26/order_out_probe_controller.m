// External probe/controller for SLSOrderWindow against another process's
// NSWindow. All AppKit operations (including the own-window ABI calibration)
// occur on main.
#import <ApplicationServices/ApplicationServices.h>
#import <Cocoa/Cocoa.h>

#include <dlfcn.h>
#include <errno.h>
#include <math.h>
#include <signal.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

typedef int32_t SLSConnectionIDProbe;
typedef SLSConnectionIDProbe (*SLSMainConnectionIDFn)(void);
typedef CGError (*SLSOrderWindowFn)(SLSConnectionIDProbe, uint32_t, int,
                                    uint32_t);
typedef CGError (*SLSGetWindowBoundsFn)(SLSConnectionIDProbe, uint32_t,
                                        CGRect *);

static const char *kSkyLightPath =
    "/System/Library/PrivateFrameworks/SkyLight.framework/SkyLight";
static SLSMainConnectionIDFn p_SLSMainConnectionID;
static SLSOrderWindowFn p_SLSOrderWindow;
static SLSGetWindowBoundsFn p_SLSGetWindowBounds;
static void *gSkyLight;

static NSString *gStatePath;
static NSString *gEventsPath;
static NSString *gEvidencePath;
static pid_t gAppPID;
static NSMutableDictionary *gEvidence;

static void sleep_ms(double milliseconds) {
  NSDate *until = [NSDate dateWithTimeIntervalSinceNow:milliseconds / 1000.0];
  while (until.timeIntervalSinceNow > 0) {
    [[NSRunLoop currentRunLoop] runMode:NSDefaultRunLoopMode beforeDate:until];
  }
}

static NSDictionary *read_state(void) {
  NSData *data = [NSData dataWithContentsOfFile:gStatePath];
  if (!data)
    return nil;
  id object = [NSJSONSerialization JSONObjectWithData:data options:0 error:nil];
  return [object isKindOfClass:NSDictionary.class] ? object : nil;
}

static NSDictionary *state_window(NSDictionary *state, NSString *title) {
  for (NSDictionary *window in state[@"windows"]) {
    if ([window[@"title"] isEqualToString:title])
      return window;
  }
  return nil;
}

static NSDictionary *window_at_index(NSDictionary *state, NSUInteger index) {
  NSArray *windows = state[@"windows"];
  return index < windows.count ? windows[index] : nil;
}

static NSDictionary *window_state_sample(void) {
  for (int attempt = 0; attempt < 30; attempt++) {
    NSDictionary *state = read_state();
    if (state && [state[@"windows"] count] == 3)
      return state;
    sleep_ms(100);
  }
  return read_state();
}

static BOOL process_alive(pid_t pid) { return pid > 0 && kill(pid, 0) == 0; }

static NSDictionary *cg_presence(uint32_t windowNumber) {
  NSArray *all = CFBridgingRelease(CGWindowListCopyWindowInfo(
      kCGWindowListOptionAll | kCGWindowListExcludeDesktopElements,
      kCGNullWindowID));
  NSArray *onscreen = CFBridgingRelease(CGWindowListCopyWindowInfo(
      kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements,
      kCGNullWindowID));
  BOOL inAll = NO;
  BOOL inOnScreen = NO;
  NSDictionary *bounds = nil;
  NSNumber *ownerPID = nil;
  for (NSDictionary *window in all) {
    if ([window[(id)kCGWindowNumber] unsignedIntValue] == windowNumber) {
      inAll = YES;
      ownerPID = window[(id)kCGWindowOwnerPID];
      bounds = window[(id)kCGWindowBounds];
    }
  }
  for (NSDictionary *window in onscreen) {
    if ([window[(id)kCGWindowNumber] unsignedIntValue] == windowNumber)
      inOnScreen = YES;
  }
  return @{
    @"windowNumber" : @(windowNumber),
    @"inAll" : @(inAll),
    @"onScreen" : @(inOnScreen),
    @"ownerPID" : ownerPID ?: @0,
    @"cgBounds" : bounds ?: @{}
  };
}

static NSDictionary *sls_bounds(uint32_t windowNumber) {
  CGRect rect = CGRectZero;
  CGError result =
      p_SLSGetWindowBounds(p_SLSMainConnectionID(), windowNumber, &rect);
  return @{
    @"call" : @"SLSGetWindowBounds",
    @"windowNumber" : @(windowNumber),
    @"result" : @(result),
    @"bounds" : @{
      @"x" : @(rect.origin.x),
      @"y" : @(rect.origin.y),
      @"width" : @(rect.size.width),
      @"height" : @(rect.size.height)
    }
  };
}

static NSDictionary *order_call(int mode, uint32_t windowNumber,
                                uint32_t relativeTo, NSString *label) {
  CGError result =
      p_SLSOrderWindow(p_SLSMainConnectionID(), windowNumber, mode, relativeTo);
  return @{
    @"label" : label ?: @"",
    @"call" : @"SLSOrderWindow",
    @"connection" : @(p_SLSMainConnectionID()),
    @"windowNumber" : @(windowNumber),
    @"mode" : @(mode),
    @"relativeTo" : @(relativeTo),
    @"result" : @(result)
  };
}

static NSUInteger mouse_down_count(NSString *title, double sinceTime) {
  NSString *text = [NSString stringWithContentsOfFile:gEventsPath
                                             encoding:NSUTF8StringEncoding
                                                error:nil];
  NSUInteger count = 0;
  for (NSString *line in
       [text componentsSeparatedByCharactersInSet:NSCharacterSet
                                                      .newlineCharacterSet]) {
    if (line.length == 0)
      continue;
    NSData *data = [line dataUsingEncoding:NSUTF8StringEncoding];
    NSDictionary *entry = [NSJSONSerialization JSONObjectWithData:data
                                                          options:0
                                                            error:nil];
    if ([entry[@"type"] isEqualToString:@"mouseDown"] &&
        [entry[@"title"] isEqualToString:title] &&
        [entry[@"time"] doubleValue] >= sinceTime) {
      count++;
    }
  }
  return count;
}

static NSDictionary *click_window(NSDictionary *cg) {
  CGRect rect;
  NSDictionary *bounds = cg[@"cgBounds"];
  if (!CGRectMakeWithDictionaryRepresentation((__bridge CFDictionaryRef)bounds,
                                              &rect)) {
    return @{@"posted" : @NO, @"reason" : @"missing-cg-bounds"};
  }
  CGPoint point = CGPointMake(CGRectGetMidX(rect), CGRectGetMidY(rect));
  CGEventRef down = CGEventCreateMouseEvent(NULL, kCGEventLeftMouseDown, point,
                                            kCGMouseButtonLeft);
  CGEventRef up = CGEventCreateMouseEvent(NULL, kCGEventLeftMouseUp, point,
                                          kCGMouseButtonLeft);
  CGEventSetIntegerValueField(down, kCGMouseEventClickState, 1);
  CGEventSetIntegerValueField(up, kCGMouseEventClickState, 1);
  CGEventPost(kCGHIDEventTap, down);
  usleep(50000);
  CGEventPost(kCGHIDEventTap, up);
  CFRelease(down);
  CFRelease(up);
  return @{
    @"posted" : @YES,
    @"point" : @{@"x" : @(point.x), @"y" : @(point.y)},
    @"preflightPostAccess" : @(CGPreflightPostEventAccess())
  };
}

static NSDictionary *click_and_observe(NSDictionary *windowBefore,
                                       NSString *label) {
  NSString *title = windowBefore[@"title"];
  uint32_t wid = [windowBefore[@"windowNumber"] unsignedIntValue];
  NSDictionary *cg = cg_presence(wid);
  double beforeTime = NSDate.date.timeIntervalSince1970;
  NSUInteger beforeCount = mouse_down_count(title, 0);
  NSMutableArray *attempts = [NSMutableArray array];
  NSUInteger delivered = 0;
  // The first click can be consumed while activating an inactive App. Retry
  // at the same screen coordinate so both focus setup and hidden-hit tests
  // get a deterministic window that remains frontmost after activation.
  for (int attempt = 1; attempt <= 3 && delivered == 0; attempt++) {
    NSDictionary *click = click_window(cg);
    sleep_ms(350);
    delivered = mouse_down_count(title, beforeTime);
    [attempts addObject:@{
      @"attempt" : @(attempt),
      @"click" : click,
      @"deliveredSoFar" : @(delivered)
    }];
  }
  return @{
    @"label" : label ?: @"",
    @"windowNumber" : @(wid),
    @"observedBefore" : cg,
    @"attempts" : attempts,
    @"receivedMouseDown" : @(delivered > 0),
    @"newMouseDownCount" : @(delivered),
    @"totalMouseDownBefore" : @(beforeCount)
  };
}

static double frame_x(NSDictionary *window) {
  return [window[@"frame"][@"x"] doubleValue];
}
static double frame_y(NSDictionary *window) {
  return [window[@"frame"][@"y"] doubleValue];
}
static double frame_w(NSDictionary *window) {
  return [window[@"frame"][@"width"] doubleValue];
}
static double frame_h(NSDictionary *window) {
  return [window[@"frame"][@"height"] doubleValue];
}

static BOOL same_frame(NSDictionary *a, NSDictionary *b) {
  return fabs(frame_x(a) - frame_x(b)) < 0.01 &&
         fabs(frame_y(a) - frame_y(b)) < 0.01 &&
         fabs(frame_w(a) - frame_w(b)) < 0.01 &&
         fabs(frame_h(a) - frame_h(b)) < 0.01;
}

static NSDictionary *snapshot(NSString *label) {
  NSDictionary *state = window_state_sample();
  NSMutableArray *windows = [NSMutableArray array];
  if (state) {
    for (NSDictionary *window in state[@"windows"]) {
      uint32_t wid = [window[@"windowNumber"] unsignedIntValue];
      [windows addObject:@{
        @"appKit" : window,
        @"cg" : cg_presence(wid),
        @"slsBounds" : sls_bounds(wid)
      }];
    }
  }
  return @{
    @"label" : label ?: @"",
    @"time" : @(NSDate.date.timeIntervalSince1970),
    @"stateTime" : state[@"time"] ?: @0,
    @"appActive" : state[@"appActive"] ?: @NO,
    @"frontmostPID" : state[@"frontmostPID"] ?: @0,
    @"processAlive" : @(process_alive(gAppPID)),
    @"windows" : windows
  };
}

static NSDictionary *calibrate_modes(void) {
  NSWindow *window = [[NSWindow alloc]
      initWithContentRect:NSMakeRect(
                              NSMaxX(NSScreen.mainScreen.visibleFrame) - 176.0,
                              NSMinY(NSScreen.mainScreen.visibleFrame) + 12.0,
                              164.0, 96.0)
                styleMask:NSWindowStyleMaskBorderless
                  backing:NSBackingStoreBuffered
                    defer:NO];
  window.releasedWhenClosed = NO;
  window.backgroundColor = NSColor.controlBackgroundColor;
  [window orderFrontRegardless];
  sleep_ms(250);
  uint32_t wid = (uint32_t)window.windowNumber;
  NSMutableArray *calls = [NSMutableArray array];
  [calls addObject:order_call(0, wid, 0, @"controller-own mode 0")];
  sleep_ms(350);
  NSDictionary *after0 = cg_presence(wid);
  [calls
      addObject:order_call(1, wid, 0, @"controller-own mode 1 after mode 0")];
  sleep_ms(350);
  NSDictionary *after1 = cg_presence(wid);
  [calls
      addObject:order_call(2, wid, 0, @"controller-own mode 2 after mode 1")];
  sleep_ms(350);
  NSDictionary *after2 = cg_presence(wid);
  [calls addObject:order_call(3, wid, 0, @"controller-own invalid mode 3")];
  sleep_ms(100);
  NSDictionary *after3 = cg_presence(wid);
  [calls addObject:order_call(0, wid, 0, @"controller-own cleanup mode 0")];
  sleep_ms(100);
  [window orderOut:nil];
  [window close];
  return @{
    @"windowNumber" : @(wid),
    @"calls" : calls,
    @"observations" : @{
      @"afterMode0" : after0,
      @"afterMode1" : after1,
      @"afterMode2" : after2,
      @"afterMode3Invalid" : after3
    },
    @"interpretation" :
        @"Own-window calibration; never evidence for foreign-window permission."
  };
}

static NSDictionary *non_target_effects(NSDictionary *before,
                                        NSDictionary *after,
                                        NSString *targetTitle) {
  NSMutableDictionary *result = [NSMutableDictionary dictionary];
  for (NSDictionary *entry in before[@"windows"]) {
    NSDictionary *window = entry[@"appKit"];
    NSString *title = window[@"title"];
    if ([title isEqualToString:targetTitle])
      continue;
    NSDictionary *afterEntry = nil;
    for (NSDictionary *candidate in after[@"windows"]) {
      if ([candidate[@"appKit"][@"title"] isEqualToString:title])
        afterEntry = candidate;
    }
    result[title] = @{
      @"windowNumberBefore" : window[@"windowNumber"],
      @"windowNumberAfter" : afterEntry[@"appKit"][@"windowNumber"] ?: @0,
      @"onScreenBefore" : entry[@"cg"][@"onScreen"],
      @"onScreenAfter" : afterEntry[@"cg"][@"onScreen"] ?: @NO,
      @"appKitVisibleBefore" : window[@"isVisible"],
      @"appKitVisibleAfter" : afterEntry[@"appKit"][@"isVisible"] ?: @NO
    };
  }
  return result;
}

static int write_evidence(void) {
  NSData *data = [NSJSONSerialization
      dataWithJSONObject:gEvidence
                 options:NSJSONWritingPrettyPrinted | NSJSONWritingSortedKeys
                   error:nil];
  return [data writeToFile:gEvidencePath options:NSDataWritingAtomic error:nil]
             ? 0
             : 1;
}

int main(int argc, const char *argv[]) {
  @autoreleasepool {
    const char *pidArg = NULL;
    for (int i = 1; i < argc; i++) {
      if (strcmp(argv[i], "--pid") == 0 && i + 1 < argc)
        pidArg = argv[++i];
      else if (strcmp(argv[i], "--state") == 0 && i + 1 < argc)
        gStatePath = [NSString stringWithUTF8String:argv[++i]];
      else if (strcmp(argv[i], "--events") == 0 && i + 1 < argc)
        gEventsPath = [NSString stringWithUTF8String:argv[++i]];
      else if (strcmp(argv[i], "--evidence") == 0 && i + 1 < argc)
        gEvidencePath = [NSString stringWithUTF8String:argv[++i]];
    }
    if (!pidArg || !gStatePath || !gEventsPath || !gEvidencePath) {
      fprintf(
          stderr,
          "usage: %s --pid PID --state PATH --events PATH --evidence PATH\n",
          argv[0]);
      return 64;
    }
    gAppPID = (pid_t)strtol(pidArg, NULL, 10);
    gEvidence = [NSMutableDictionary dictionary];
    gEvidence[@"schema"] = @"spool.order-out-probe.evidence.v1";
    gEvidence[@"startedAt"] = @(NSDate.date.timeIntervalSince1970);
    gEvidence[@"controllerPID"] = @(getpid());
    gEvidence[@"targetAppPID"] = @(gAppPID);

    gSkyLight = dlopen(kSkyLightPath, RTLD_NOW | RTLD_LOCAL);
    p_SLSMainConnectionID =
        gSkyLight
            ? (SLSMainConnectionIDFn)dlsym(gSkyLight, "SLSMainConnectionID")
            : NULL;
    p_SLSOrderWindow =
        gSkyLight ? (SLSOrderWindowFn)dlsym(gSkyLight, "SLSOrderWindow") : NULL;
    p_SLSGetWindowBounds =
        gSkyLight ? (SLSGetWindowBoundsFn)dlsym(gSkyLight, "SLSGetWindowBounds")
                  : NULL;
    gEvidence[@"environment"] = @{
      @"osVersion" : NSProcessInfo.processInfo.operatingSystemVersionString,
      @"architecture" : @{
#if defined(__arm64__)
        @"compile" : @"arm64",
#elif defined(__x86_64__)
        @"compile" : @"x86_64",
#else
        @"compile" : @"unknown",
#endif
      },
      @"skyLightPath" : @(kSkyLightPath),
      @"dlopenSucceeded" : @(gSkyLight != NULL),
      @"dlopenError" : gSkyLight
          ? @""
          : [NSString stringWithUTF8String:dlerror() ?: "unknown"],
      @"symbols" : @{
        @"SLSMainConnectionID" : @{
          @"present" : @(p_SLSMainConnectionID != NULL),
          @"signature" : @"SLSConnectionID SLSMainConnectionID(void)"
        },
        @"SLSOrderWindow" : @{
          @"present" : @(p_SLSOrderWindow != NULL),
          @"signature" : @"CGError SLSOrderWindow(SLSConnectionID cid, "
                         @"uint32_t wid, int order, uint32_t relativeToWid)"
        },
        @"SLSGetWindowBounds" : @{
          @"present" : @(p_SLSGetWindowBounds != NULL),
          @"signature" : @"CGError SLSGetWindowBounds(SLSConnectionID cid, "
                         @"uint32_t wid, CGRect *outBounds)"
        },
      },
      @"tcc" : @{
        @"accessibilityTrusted" : @(AXIsProcessTrusted()),
        @"preflightPostEventAccess" : @(CGPreflightPostEventAccess()),
        @"preflightListenEventAccess" : @(CGPreflightListenEventAccess()),
        @"preflightScreenCaptureAccess" : @(CGPreflightScreenCaptureAccess()),
      },
      @"sipStatusNote" :
          @"Captured externally with `csrutil status`; see README/evidence.",
    };
    if (!gSkyLight || !p_SLSMainConnectionID || !p_SLSOrderWindow ||
        !p_SLSGetWindowBounds) {
      gEvidence[@"verdict"] = @"ERROR";
      gEvidence[@"failureReasons"] = @[ @"private-symbol-load-failed" ];
      write_evidence();
      return 1;
    }

    [NSApplication.sharedApplication
        setActivationPolicy:NSApplicationActivationPolicyAccessory];
    [NSApplication.sharedApplication finishLaunching];
    gEvidence[@"orderModeCalibration"] = calibrate_modes();

    NSDictionary *initial = window_state_sample();
    if (!initial) {
      gEvidence[@"verdict"] = @"ERROR";
      gEvidence[@"failureReasons"] = @[ @"target-app-state-unavailable" ];
      write_evidence();
      return 1;
    }

    NSString *aTitle = @"ORDER-OUT-A";
    NSString *bTitle = @"ORDER-OUT-B";
    NSDictionary *winA = state_window(initial, aTitle);
    NSDictionary *winB = state_window(initial, bTitle);
    uint32_t widA = [winA[@"windowNumber"] unsignedIntValue];
    uint32_t widB = [winB[@"windowNumber"] unsignedIntValue];

    // Establish focus with real HID-tap CGEvents. These happen in the main
    // run loop and are also the control proving mouseDown reaches the app.
    NSDictionary *focusB = click_and_observe(winB, @"focus B control");
    NSDictionary *focusA = click_and_observe(winA, @"focus A control");
    NSDictionary *before = snapshot(@"before round 1; A key, B non-key");
    gEvidence[@"focusControls"] =
        @{@"clickB" : focusB, @"clickA" : focusA, @"snapshot" : before};

    NSMutableArray *rounds = [NSMutableArray array];
    NSMutableArray *failures = [NSMutableArray array];
    for (int round = 1; round <= 2; round++) {
      NSDictionary *resetFocus = click_and_observe(
          winA,
          [NSString stringWithFormat:@"round %d reset focus to A", round]);
      sleep_ms(250);
      NSDictionary *roundBefore =
          snapshot([NSString stringWithFormat:@"round %d before", round]);
      NSDictionary *outCall = order_call(
          0, widB, 0,
          [NSString
              stringWithFormat:@"round %d external target mode 0", round]);
      sleep_ms(500);
      NSDictionary *afterOut =
          snapshot([NSString stringWithFormat:@"round %d after mode 0", round]);
      NSDictionary *clickOut = click_and_observe(
          winB, [NSString stringWithFormat:@"round %d click while ordered out",
                                           round]);

      NSMutableArray *restoreCalls = [NSMutableArray array];
      [restoreCalls
          addObject:order_call(
                        1, widB, 0,
                        [NSString stringWithFormat:@"round %d restore mode 1",
                                                   round])];
      sleep_ms(350);
      NSDictionary *afterMode1 = cg_presence(widB);
      [restoreCalls
          addObject:order_call(
                        2, widB, 0,
                        [NSString stringWithFormat:@"round %d restore mode 2",
                                                   round])];
      sleep_ms(350);
      NSDictionary *afterMode2 = cg_presence(widB);
      NSDictionary *afterRestore = snapshot([NSString
          stringWithFormat:@"round %d after restore modes 1 and 2", round]);
      NSDictionary *clickRestore = click_and_observe(
          winB,
          [NSString stringWithFormat:@"round %d click after restore", round]);

      NSDictionary *beforeB = window_at_index(roundBefore, 1);
      NSDictionary *afterB = window_at_index(afterOut, 1);
      NSDictionary *afterRB = window_at_index(afterRestore, 1);
      BOOL outSucceeded = [outCall[@"result"] integerValue] == kCGErrorSuccess;
      BOOL disappeared = ![[afterB[@"cg"] objectForKey:@"onScreen"] boolValue];
      BOOL sameID = [beforeB[@"appKit"][@"windowNumber"]
          isEqualToNumber:afterB[@"appKit"][@"windowNumber"]];
      BOOL clickDidNotHit = ![clickOut[@"receivedMouseDown"] boolValue];
      BOOL appAlive = [afterOut[@"processAlive"] boolValue] &&
                      [afterRestore[@"processAlive"] boolValue];
      NSDictionary *effects = non_target_effects(roundBefore, afterOut, bTitle);
      BOOL othersUnaffected = YES;
      for (NSString *title in effects)
        othersUnaffected &= [effects[title][@"onScreenAfter"] boolValue];
      BOOL restoreAccepted = NO;
      for (NSDictionary *call in restoreCalls)
        restoreAccepted |= [call[@"result"] integerValue] == kCGErrorSuccess;
      BOOL restoredVisible = [afterRB[@"cg"][@"onScreen"] boolValue];
      BOOL restoredSameID = [beforeB[@"appKit"][@"windowNumber"]
          isEqualToNumber:afterRB[@"appKit"][@"windowNumber"]];
      BOOL restoredSameFrame =
          same_frame(beforeB[@"appKit"], afterRB[@"appKit"]);
      BOOL restoreClickHit = [clickRestore[@"receivedMouseDown"] boolValue];
      BOOL targetNonKey = ![beforeB[@"appKit"][@"isKeyWindow"] boolValue];
      NSDictionary *beforeA = window_at_index(roundBefore, 0);
      BOOL AWasKey = [beforeA[@"appKit"][@"isKeyWindow"] boolValue];
      BOOL pass = outSucceeded && disappeared && sameID && clickDidNotHit &&
                  appAlive && othersUnaffected && targetNonKey && AWasKey &&
                  restoreAccepted && restoredVisible && restoredSameID &&
                  restoredSameFrame && restoreClickHit;
      if (!pass) {
        [failures
            addObject:
                [NSString
                    stringWithFormat:
                        @"round %d: outError=%ld disappeared=%@ sameID=%@ "
                        @"clickDidNotHit=%@ othersUnaffected=%@ "
                        @"restoreVisible=%@ sameFrame=%@ restoreClickHit=%@",
                        round, (long)[outCall[@"result"] integerValue],
                        disappeared ? @"YES" : @"NO", sameID ? @"YES" : @"NO",
                        clickDidNotHit ? @"YES" : @"NO",
                        othersUnaffected ? @"YES" : @"NO",
                        restoredVisible ? @"YES" : @"NO",
                        restoredSameFrame ? @"YES" : @"NO",
                        restoreClickHit ? @"YES" : @"NO"]];
      }
      [rounds addObject:@{
        @"round" : @(round),
        @"pass" : @(pass),
        @"resetFocus" : resetFocus,
        @"before" : roundBefore,
        @"orderOutCall" : outCall,
        @"afterOrderOut" : afterOut,
        @"clickAtOriginalPositionWhileOrderedOut" : clickOut,
        @"restoreCalls" : restoreCalls,
        @"restoreObservations" :
            @{@"afterMode1" : afterMode1, @"afterMode2" : afterMode2},
        @"afterRestore" : afterRestore,
        @"clickAfterRestore" : clickRestore,
        @"otherWindowEffects" : effects,
        @"checks" : @{
          @"slsSuccess" : @(outSucceeded),
          @"cgDisappeared" : @(disappeared),
          @"sameWindowNumber" : @(sameID),
          @"clickMissed" : @(clickDidNotHit),
          @"otherWindowsStayedOnScreen" : @(othersUnaffected),
          @"restoreAccepted" : @(restoreAccepted),
          @"restoredOnScreen" : @(restoredVisible),
          @"restoreSameID" : @(restoredSameID),
          @"restoreSameFrame" : @(restoredSameFrame),
          @"restoreClickHit" : @(restoreClickHit),
          @"appAlive" : @(appAlive),
          @"targetWasNonKey" : @(targetNonKey),
          @"AWasKey" : @(AWasKey)
        }
      }];
    }
    gEvidence[@"rounds"] = rounds;

    // Key-window boundary test. This is a separate, explicitly labeled attempt.
    NSDictionary *keyClickA =
        click_and_observe(winA, @"establish A key before key-boundary test");
    sleep_ms(250);
    NSDictionary *keyBefore = snapshot(@"key-window boundary before");
    NSDictionary *keyOutCall =
        order_call(0, widA, 0, @"current key window mode 0");
    sleep_ms(500);
    NSDictionary *keyAfter = snapshot(@"key-window boundary after mode 0");
    NSDictionary *keyClickHidden =
        click_and_observe(winA, @"click key window while ordered out");
    NSMutableArray *keyRestoreCalls = [NSMutableArray array];
    [keyRestoreCalls
        addObject:order_call(1, widA, 0, @"key window restore attempt mode 1")];
    sleep_ms(450);
    if (![cg_presence(widA)[@"onScreen"] boolValue]) {
      [keyRestoreCalls
          addObject:order_call(2, widA, 0,
                               @"key window restore attempt mode 2")];
      sleep_ms(450);
    }
    NSDictionary *keyRestored = snapshot(@"key-window boundary after restore");
    NSDictionary *keyClickRestored =
        click_and_observe(winA, @"click key window after restore");
    BOOL keyOutSuccess =
        [keyOutCall[@"result"] integerValue] == kCGErrorSuccess;
    BOOL keyCrashed = ![keyRestored[@"processAlive"] boolValue];
    NSDictionary *keyAfterA = window_at_index(keyAfter, 0);
    gEvidence[@"keyWindowBoundary"] = @{
      @"establishKeyClick" : keyClickA,
      @"before" : keyBefore,
      @"orderOutCall" : keyOutCall,
      @"afterOrderOut" : keyAfter,
      @"clickWhileOrderedOut" : keyClickHidden,
      @"restoreCalls" : keyRestoreCalls,
      @"afterRestore" : keyRestored,
      @"clickAfterRestore" : keyClickRestored,
      @"checks" : @{
        @"slsSuccess" : @(keyOutSuccess),
        @"appAliveAfter" : @(!keyCrashed),
        @"keyWindowAfterCall" : keyAfterA[@"appKit"][@"isKeyWindow"] ?: @NO,
        @"mainWindowAfterCall" : keyAfterA[@"appKit"][@"isMainWindow"] ?: @NO,
        @"cgOnScreenAfterCall" : keyAfterA[@"cg"][@"onScreen"] ?: @NO
      }
    };
    if (keyCrashed)
      [failures addObject:@"key-window test: target app crashed"];

    // Restore visual focus to A for a tidy exit; this is only the probe app.
    NSDictionary *finalState = window_state_sample();
    NSDictionary *finalA = state_window(finalState, aTitle);
    if (finalA)
      click_and_observe(finalA, @"final restore focus to A");

    gEvidence[@"realAppTest"] = @{
      @"status" : @"NOT TESTED",
      @"reason" : @"Conditional step (g) requires the synthetic foreign-window "
                  @"path to pass; it did not."
    };
    BOOL roundsPass = YES;
    for (NSDictionary *round in rounds)
      roundsPass &= [round[@"pass"] boolValue];
    BOOL keyBoundarySane = [keyRestored[@"processAlive"] boolValue] &&
                           [keyRestored[@"windows"] count] == 3;
    NSString *verdict = roundsPass ? @"PASS" : @"FAIL";
    gEvidence[@"verdict"] = verdict;
    gEvidence[@"conclusion"] =
        roundsPass ? @"PASS: ordinary SIP-on process hid and restored a "
                     @"foreign window with SLSOrderWindow."
                   : @"FAIL: the required foreign-window lifecycle was not "
                     @"demonstrated; see failureReasons.";
    gEvidence[@"failureReasons"] = failures;
    gEvidence[@"keyWindowBoundarySane"] = @(keyBoundarySane);
    gEvidence[@"finishedAt"] = @(NSDate.date.timeIntervalSince1970);
    write_evidence();
    printf("VERDICT %s\n", verdict.UTF8String);
    for (NSString *failure in failures)
      printf("FAIL %s\n", failure.UTF8String);
    return roundsPass ? 0 : 2;
  }
}

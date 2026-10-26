// Isolated foreign-window target for the 2026-10-26 SLSOrderWindow probe.
//
// This process owns three ordinary NSWindows. It never calls a private API and
// never touches another application's windows. Every AppKit call and every
// periodic state sample runs on this process's main thread.
#import <ApplicationServices/ApplicationServices.h>
#import <Cocoa/Cocoa.h>

#include <signal.h>
#include <stdatomic.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

static NSString *gStatePath;
static NSString *gEventsPath;
static NSMutableArray<NSWindow *> *gWindows;
static NSFileHandle *gEventsHandle;
static NSTimer *gStateTimer;
static volatile sig_atomic_t gStopRequested;
static dispatch_source_t gSignalSource;

static NSString *json_line(NSDictionary *object) {
  NSError *error = nil;
  NSData *data = [NSJSONSerialization dataWithJSONObject:object
                                                 options:0
                                                   error:&error];
  if (!data) {
    return [NSString stringWithFormat:@"{\"error\":\"json:%@\"}\n",
                                      error.localizedDescription];
  }
  return [NSString
      stringWithFormat:@"%@\n",
                       [[NSString alloc] initWithData:data
                                             encoding:NSUTF8StringEncoding]];
}

@interface ProbeContentView : NSView
@property(nonatomic, copy) NSString *probeTitle;
@end

@implementation ProbeContentView
- (BOOL)acceptsFirstResponder {
  return YES;
}

- (void)mouseDown:(NSEvent *)event {
  NSPoint p = [self convertPoint:event.locationInWindow fromView:nil];
  NSDictionary *entry = @{
    @"time" : @(NSDate.date.timeIntervalSince1970),
    @"type" : @"mouseDown",
    @"title" : self.probeTitle ?: @"",
    @"windowNumber" : @(self.window.windowNumber),
    @"windowX" : @(event.locationInWindow.x),
    @"windowY" : @(event.locationInWindow.y),
    @"viewX" : @(p.x),
    @"viewY" : @(p.y),
  };
  NSData *data = [json_line(entry) dataUsingEncoding:NSUTF8StringEncoding];
  @synchronized(gEventsHandle) {
    [gEventsHandle seekToEndOfFile];
    [gEventsHandle writeData:data];
    [gEventsHandle synchronizeFile];
  }
}
@end

static NSWindow *make_window(NSString *title, NSRect frame, NSInteger index) {
  NSWindow *window = [[NSWindow alloc]
      initWithContentRect:frame
                styleMask:(NSWindowStyleMaskTitled | NSWindowStyleMaskClosable |
                           NSWindowStyleMaskMiniaturizable |
                           NSWindowStyleMaskResizable)
                  backing:NSBackingStoreBuffered
                    defer:NO];
  window.title = title;
  window.releasedWhenClosed = NO;
  ProbeContentView *view = [[ProbeContentView alloc]
      initWithFrame:NSMakeRect(0, 0, frame.size.width, frame.size.height)];
  view.probeTitle = title;
  view.wantsLayer = YES;
  view.layer.backgroundColor =
      [NSColor colorWithCalibratedHue:(CGFloat)index / 3.0
                           saturation:0.35
                           brightness:0.92
                                alpha:1.0]
          .CGColor;
  window.contentView = view;
  [window setFrame:frame display:YES];
  [window orderFrontRegardless];
  return window;
}

static NSDictionary *window_state(NSWindow *window) {
  NSRect frame = window.frame;
  return @{
    @"title" : window.title ?: @"",
    @"windowNumber" : @(window.windowNumber),
    @"frame" : @{
      @"x" : @(frame.origin.x),
      @"y" : @(frame.origin.y),
      @"width" : @(frame.size.width),
      @"height" : @(frame.size.height)
    },
    @"isVisible" : @(window.isVisible),
    @"isMiniaturized" : @(window.isMiniaturized),
    @"isKeyWindow" : @(window.isKeyWindow),
    @"isMainWindow" : @(window.isMainWindow),
    @"occlusionStateVisible" :
        @((window.occlusionState & NSWindowOcclusionStateVisible) != 0),
    @"contentView" : NSStringFromClass(window.contentView.class),
  };
}

static void write_state(void) {
  NSMutableArray *states = [NSMutableArray arrayWithCapacity:gWindows.count];
  for (NSWindow *window in gWindows) {
    [states addObject:window_state(window)];
  }
  NSDictionary *state = @{
    @"schema" : @"spool.order-out-probe.app-state.v1",
    @"time" : @(NSDate.date.timeIntervalSince1970),
    @"pid" : @(getpid()),
    @"mainThread" : @(NSThread.isMainThread),
    @"appActive" : @(NSApp.isActive),
    @"appHidden" : @(NSApp.isHidden),
    @"frontmostPID" :
        @(NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier),
    @"windows" : states,
  };
  NSData *data =
      [NSJSONSerialization dataWithJSONObject:state
                                      options:NSJSONWritingPrettyPrinted
                                        error:nil];
  [data writeToFile:gStatePath options:NSDataWritingAtomic error:nil];
}

static void finish_if_requested(void) {
  if (gStopRequested) {
    write_state();
    [NSApp terminate:nil];
  }
}

static void install_signal_handler(void) {
  signal(SIGTERM, SIG_IGN);
  signal(SIGINT, SIG_IGN);
  gSignalSource = dispatch_source_create(DISPATCH_SOURCE_TYPE_SIGNAL, SIGTERM,
                                         0, dispatch_get_main_queue());
  __weak dispatch_source_t weakSource = gSignalSource;
  dispatch_source_set_event_handler(gSignalSource, ^{
    (void)weakSource;
    gStopRequested = 1;
  });
  dispatch_resume(gSignalSource);
}

int main(int argc, const char *argv[]) {
  @autoreleasepool {
    NSString *statePath = nil;
    NSString *eventsPath = nil;
    for (int i = 1; i + 1 < argc; i++) {
      if (strcmp(argv[i], "--state-path") == 0)
        statePath = [NSString stringWithUTF8String:argv[++i]];
      if (strcmp(argv[i], "--events-path") == 0)
        eventsPath = [NSString stringWithUTF8String:argv[++i]];
    }
    if (!statePath || !eventsPath) {
      fprintf(stderr, "usage: %s --state-path PATH --events-path PATH\n",
              argv[0]);
      return 64;
    }
    gStatePath = statePath;
    gEventsPath = eventsPath;
    [NSFileManager.defaultManager createFileAtPath:eventsPath
                                          contents:[NSData data]
                                        attributes:nil];
    gEventsHandle = [NSFileHandle fileHandleForWritingAtPath:eventsPath];
    gWindows = [NSMutableArray arrayWithCapacity:3];

    NSApplication *app = NSApplication.sharedApplication;
    [app setActivationPolicy:NSApplicationActivationPolicyRegular];
    [app finishLaunching];
    install_signal_handler();

    NSScreen *screen = NSScreen.mainScreen;
    NSRect visible = screen.visibleFrame;
    CGFloat top = NSMaxY(visible) - 48.0;
    CGFloat w = 480.0;
    CGFloat h = 300.0;
    NSRect frameA = NSMakeRect(NSMinX(visible) + 72.0, top - h, w, h);
    NSRect frameB = NSMakeRect(NSMinX(visible) + 600.0, top - h, w, h);
    NSRect frameC =
        NSMakeRect(NSMinX(visible) + 336.0, top - 2.0 * h - 24.0, w, h);

    [gWindows addObject:make_window(@"ORDER-OUT-A", frameA, 0)];
    [gWindows addObject:make_window(@"ORDER-OUT-B", frameB, 1)];
    [gWindows addObject:make_window(@"ORDER-OUT-C", frameC, 2)];
    [app activateIgnoringOtherApps:YES];
    [gWindows[0] makeKeyAndOrderFront:nil];
    write_state();

    gStateTimer = [NSTimer scheduledTimerWithTimeInterval:0.1
                                                  repeats:YES
                                                    block:^(NSTimer *timer) {
                                                      (void)timer;
                                                      finish_if_requested();
                                                      write_state();
                                                    }];
    [NSRunLoop.mainRunLoop addTimer:gStateTimer forMode:NSRunLoopCommonModes];
    [app run];
    [gStateTimer invalidate];
    [gEventsHandle closeFile];
  }
  return 0;
}

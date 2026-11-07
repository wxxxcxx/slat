#import <Cocoa/Cocoa.h>
#include <unistd.h>

static NSString *const kProbeStatePath = @"/tmp/spool-stack-probe-20261025/state.json";

static void write_state(NSArray<NSWindow *> *windows, NSString *phase) {
    NSMutableArray *rows = [NSMutableArray arrayWithCapacity:windows.count];
    for (NSUInteger i = 0; i < windows.count; i++) {
        NSWindow *window = windows[i];
        [rows addObject:@{
            @"index": @(i + 1),
            @"title": window.title ?: @"",
            @"window_number": @((unsigned int)window.windowNumber),
            @"frame": NSStringFromRect(window.frame),
            @"content_rect": NSStringFromRect(window.contentLayoutRect),
            @"content_min": NSStringFromSize(window.contentMinSize),
            @"content_max": NSStringFromSize(window.contentMaxSize),
            @"visible": @(window.isVisible),
            @"miniaturized": @(window.isMiniaturized),
        }];
    }
    NSDictionary *state = @{
        @"phase": phase,
        @"pid": @(getpid()),
        @"captured_at": [[NSISO8601DateFormatter new] stringFromDate:[NSDate date]],
        @"windows": rows,
    };
    NSData *data = [NSJSONSerialization dataWithJSONObject:state options:NSJSONWritingPrettyPrinted error:nil];
    [data writeToFile:kProbeStatePath atomically:YES];
}

@interface ProbeDelegate : NSObject <NSApplicationDelegate, NSWindowDelegate>
@property(strong) NSMutableArray<NSWindow *> *windows;
- (void)installWindows;
@end

@implementation ProbeDelegate
- (void)installWindows {
    self.windows = [NSMutableArray array];
    NSWindowStyleMask style = NSWindowStyleMaskTitled | NSWindowStyleMaskClosable |
                              NSWindowStyleMaskMiniaturizable | NSWindowStyleMaskResizable;
    for (NSUInteger i = 0; i < 10; i++) {
        NSRect contentRect = NSMakeRect(120.0 + 36.0 * i, 120.0 + 50.0 * i, 520.0, 200.0);
        NSWindow *window = [[NSWindow alloc] initWithContentRect:contentRect styleMask:style
                                                         backing:NSBackingStoreBuffered defer:NO];
        window.title = [NSString stringWithFormat:@"Spool Stack Probe %lu", (unsigned long)(i + 1)];
        window.contentMinSize = NSMakeSize(400, 100);
        window.contentMaxSize = NSMakeSize(600, 700);
        window.delegate = self;
        [self.windows addObject:window];
        [window orderFront:nil];
    }
    [NSApp activateIgnoringOtherApps:YES];
    write_state(self.windows, @"created");
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(1.0 * NSEC_PER_SEC)), dispatch_get_main_queue(), ^{
        for (NSWindow *window in self.windows) {
            window.contentMinSize = NSMakeSize(401, 101);
            window.contentMaxSize = NSMakeSize(601, 701);
            window.contentMinSize = NSMakeSize(400, 100);
            window.contentMaxSize = NSMakeSize(600, 700);
        }
        write_state(self.windows, @"constraints-refreshed");
    });
    [NSTimer scheduledTimerWithTimeInterval:0.25 repeats:YES block:^(NSTimer *timer) {
        (void)timer;
        write_state(self.windows, @"running");
    }];
}

- (void)windowDidResize:(NSNotification *)notification {
    (void)notification;
    write_state(self.windows, @"resized");
}
- (void)windowDidMove:(NSNotification *)notification {
    (void)notification;
    write_state(self.windows, @"moved");
}
- (BOOL)applicationShouldTerminateAfterLastWindowClosed:(NSApplication *)sender {
    (void)sender;
    return YES;
}
@end

int main(int argc, const char *argv[]) {
    (void)argc; (void)argv;
    @autoreleasepool {
        NSApplication *app = [NSApplication sharedApplication];
        [app setActivationPolicy:NSApplicationActivationPolicyAccessory];
        ProbeDelegate *delegate = [ProbeDelegate new];
        app.delegate = delegate;
        [app finishLaunching];
        [delegate installWindows];
        [app run];
    }
    return 0;
}

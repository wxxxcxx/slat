#import <Cocoa/Cocoa.h>
#include <unistd.h>

static NSString *const kProbeStatePath = @"/tmp/spool-height-probe-20261024/state.json";

static void write_state(NSWindow *a, NSWindow *b, NSString *phase) {
    NSDictionary *state = @{
        @"phase": phase,
        @"pid": @(getpid()),
        @"a_window": @((unsigned int)a.windowNumber),
        @"b_window": @((unsigned int)b.windowNumber),
        @"a_frame": NSStringFromRect(a.frame),
        @"b_frame": NSStringFromRect(b.frame),
        @"a_content_rect": NSStringFromRect(a.contentLayoutRect),
        @"b_content_rect": NSStringFromRect(b.contentLayoutRect),
        @"a_content_min": NSStringFromSize(a.contentMinSize),
        @"a_content_max": NSStringFromSize(a.contentMaxSize),
        @"b_content_min": NSStringFromSize(b.contentMinSize),
        @"b_content_max": NSStringFromSize(b.contentMaxSize),
    };
    NSData *data = [NSJSONSerialization dataWithJSONObject:state options:NSJSONWritingPrettyPrinted error:nil];
    [data writeToFile:kProbeStatePath atomically:YES];
}

@interface ProbeDelegate : NSObject <NSApplicationDelegate, NSWindowDelegate>
@property(strong) NSWindow *a;
@property(strong) NSWindow *b;
- (void)installWindows;
@end

@implementation ProbeDelegate
- (void)installWindows {
    NSRect aRect = NSMakeRect(120, 160, 520, 800);
    NSRect bRect = NSMakeRect(700, 160, 520, 820);
    NSWindowStyleMask style = NSWindowStyleMaskTitled | NSWindowStyleMaskClosable |
                              NSWindowStyleMaskMiniaturizable | NSWindowStyleMaskResizable;
    self.a = [[NSWindow alloc] initWithContentRect:aRect styleMask:style
                                           backing:NSBackingStoreBuffered defer:NO];
    self.b = [[NSWindow alloc] initWithContentRect:bRect styleMask:style
                                           backing:NSBackingStoreBuffered defer:NO];
    self.a.title = @"Spool Height Probe A";
    self.b.title = @"Spool Height Probe B";
    self.a.contentMinSize = NSMakeSize(400, 200);
    self.a.contentMaxSize = NSMakeSize(900, 2000);
    self.b.contentMinSize = NSMakeSize(400, 800);
    self.b.contentMaxSize = NSMakeSize(900, 1200);
    self.a.delegate = self;
    self.b.delegate = self;
    [self.a center];
    self.b.frameOrigin = NSMakePoint(NSMaxX(self.a.frame) + 30, self.a.frame.origin.y + 100);
    [self.a makeKeyAndOrderFront:nil];
    [self.b orderFront:nil];
    [NSApp activateIgnoringOtherApps:YES];
    write_state(self.a, self.b, @"created");
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(1.0 * NSEC_PER_SEC)), dispatch_get_main_queue(), ^{
        self.b.contentMinSize = NSMakeSize(401, 801);
        self.b.contentMaxSize = NSMakeSize(901, 1201);
        self.b.contentMinSize = NSMakeSize(400, 800);
        self.b.contentMaxSize = NSMakeSize(900, 1200);
        self.a.contentMinSize = NSMakeSize(401, 201);
        self.a.contentMaxSize = NSMakeSize(901, 2001);
        self.a.contentMinSize = NSMakeSize(400, 200);
        self.a.contentMaxSize = NSMakeSize(900, 2000);
        write_state(self.a, self.b, @"constraints-refreshed");
    });
    [NSTimer scheduledTimerWithTimeInterval:0.5 repeats:YES block:^(NSTimer *timer) {
        (void)timer;
        write_state(self.a, self.b, @"running");
    }];
}

- (void)windowDidResize:(NSNotification *)notification {
    (void)notification;
    write_state(self.a, self.b, @"resized");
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

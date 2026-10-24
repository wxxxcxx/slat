#import <ApplicationServices/ApplicationServices.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>

static CGEventRef mouse_event(CGEventType type, CGPoint point) {
    return CGEventCreateMouseEvent(NULL, type, point, kCGMouseButtonLeft);
}

int main(int argc, const char *argv[]) {
    if (argc != 4) {
        fprintf(stderr, "usage: %s <x> <y> <dy>\\n", argv[0]);
        return 2;
    }
    CGPoint start = CGPointMake(atof(argv[1]), atof(argv[2]));
    double dy = atof(argv[3]);
    CGWarpMouseCursorPosition(start);
    usleep(250000);
    CGEventRef down = mouse_event(kCGEventLeftMouseDown, start);
    CGEventPost(kCGHIDEventTap, down);
    CFRelease(down);
    usleep(250000);
    for (int i = 1; i <= 20; i++) {
        CGPoint p = CGPointMake(start.x, start.y + dy * (double)i / 20.0);
        CGEventRef drag = mouse_event(kCGEventLeftMouseDragged, p);
        CGEventPost(kCGHIDEventTap, drag);
        CFRelease(drag);
        usleep(30000);
    }
    CGPoint end = CGPointMake(start.x, start.y + dy);
    CGEventRef up = mouse_event(kCGEventLeftMouseUp, end);
    CGEventPost(kCGHIDEventTap, up);
    CFRelease(up);
    usleep(300000);
    printf("drag start=(%.1f,%.1f) end=(%.1f,%.1f) dy=%.1f\\n", start.x, start.y, end.x, end.y, dy);
    return 0;
}

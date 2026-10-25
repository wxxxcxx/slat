#import <ApplicationServices/ApplicationServices.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>

int main(int argc, const char *argv[]) {
    if (argc != 4) {
        fprintf(stderr, "usage: %s <x> <y> <pixels>\\n", argv[0]);
        return 2;
    }
    CGPoint point = CGPointMake(atof(argv[1]), atof(argv[2]));
    int32_t amount = (int32_t)atoi(argv[3]);
    CGWarpMouseCursorPosition(point);
    usleep(200000);
    for (int i = 0; i < 8; i++) {
        CGEventRef event = CGEventCreateScrollWheelEvent(NULL, kCGScrollEventUnitPixel, 1, amount);
        CGEventSetLocation(event, point);
        CGEventSetFlags(event, kCGEventFlagMaskAlternate);
        CGEventPost(kCGHIDEventTap, event);
        CFRelease(event);
        usleep(30000);
    }
    printf("option-scroll point=(%.1f,%.1f) amount=%d repetitions=8\\n", point.x, point.y, amount);
    return 0;
}

#import <ApplicationServices/ApplicationServices.h>
#include <unistd.h>
int main(void) {
    CGEventRef down = CGEventCreateKeyboardEvent(NULL, 15, true); // kVK_ANSI_R
    CGEventRef up = CGEventCreateKeyboardEvent(NULL, 15, false);
    CGEventSetFlags(down, kCGEventFlagMaskAlternate);
    CGEventSetFlags(up, kCGEventFlagMaskAlternate);
    CGEventPost(kCGHIDEventTap, down);
    usleep(50000);
    CGEventPost(kCGHIDEventTap, up);
    CFRelease(down); CFRelease(up);
    return 0;
}

#import <ApplicationServices/ApplicationServices.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static CFTypeRef copy_attr(AXUIElementRef element, CFStringRef attribute) {
    CFTypeRef value = NULL;
    if (AXUIElementCopyAttributeValue(element, attribute, &value) != kAXErrorSuccess) return NULL;
    return value;
}

static void read_frame(AXUIElementRef element, CGPoint *point, CGSize *size) {
    CFTypeRef p = copy_attr(element, kAXPositionAttribute);
    CFTypeRef s = copy_attr(element, kAXSizeAttribute);
    if (p) { AXValueGetValue((AXValueRef)p, kAXValueTypeCGPoint, point); CFRelease(p); }
    if (s) { AXValueGetValue((AXValueRef)s, kAXValueTypeCGSize, size); CFRelease(s); }
}

int main(int argc, const char *argv[]) {
    if (argc != 8) {
        fprintf(stderr, "usage: %s <pid> <title> <x> <y> <width> <height> <label>\n", argv[0]);
        return 2;
    }
    pid_t pid = (pid_t)atoi(argv[1]);
    NSString *title = [NSString stringWithUTF8String:argv[2]];
    CGPoint target = CGPointMake(atof(argv[3]), atof(argv[4]));
    CGSize target_size = CGSizeMake(atof(argv[5]), atof(argv[6]));
    NSString *label = [NSString stringWithUTF8String:argv[7]];
    AXUIElementRef app = AXUIElementCreateApplication(pid);
    CFTypeRef windows_value = copy_attr(app, kAXWindowsAttribute);
    if (!windows_value || CFGetTypeID(windows_value) != CFArrayGetTypeID()) {
        fprintf(stderr, "window list unavailable\n");
        return 1;
    }
    NSArray *windows = CFBridgingRelease(windows_value);
    AXUIElementRef target_window = NULL;
    for (id candidate in windows) {
        AXUIElementRef element = (__bridge AXUIElementRef)candidate;
        CFTypeRef title_value = copy_attr(element, kAXTitleAttribute);
        NSString *candidate_title = title_value ? CFBridgingRelease(title_value) : @"";
        if ([candidate_title isEqualToString:title]) {
            target_window = (AXUIElementRef)CFRetain(element);
            break;
        }
    }
    if (!target_window) {
        fprintf(stderr, "window not found: %s\n", argv[2]);
        return 1;
    }
    CGPoint before = CGPointZero;
    CGSize before_size = CGSizeZero;
    read_frame(target_window, &before, &before_size);
    AXValueRef size_value = AXValueCreate(kAXValueTypeCGSize, &target_size);
    AXValueRef position_value = AXValueCreate(kAXValueTypeCGPoint, &target);
    AXError size_error = AXUIElementSetAttributeValue(target_window, kAXSizeAttribute, size_value);
    AXError position_error = AXUIElementSetAttributeValue(target_window, kAXPositionAttribute, position_value);
    CFRelease(size_value);
    CFRelease(position_value);
    usleep(200000);
    CGPoint after = CGPointZero;
    CGSize after_size = CGSizeZero;
    read_frame(target_window, &after, &after_size);
    printf("%s title=%s requested=(%.1f,%.1f %.1fx%.1f) before=(%.1f,%.1f %.1fx%.1f) after=(%.1f,%.1f %.1fx%.1f) size_ax=%d position_ax=%d\n",
           label.UTF8String, argv[2], target.x, target.y, target_size.width, target_size.height,
           before.x, before.y, before_size.width, before_size.height,
           after.x, after.y, after_size.width, after_size.height,
           (int)size_error, (int)position_error);
    CFRelease(target_window);
    CFRelease(app);
    return (size_error == kAXErrorSuccess && position_error == kAXErrorSuccess) ? 0 : 1;
}

// Fast CG window probe: id, pid, owner, name, onscreen, layer, alpha, bounds.
// Usage: cgprobe [pid ...]   (no args = all windows)
#include <CoreGraphics/CoreGraphics.h>
#include <CoreFoundation/CoreFoundation.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static void emit(const char *s) { fputs(s, stdout); }

static void json_escape(const char *s) {
    if (!s) return;
    for (; *s; s++) {
        unsigned char c = (unsigned char)*s;
        switch (c) {
        case '"': emit("\\\""); break;
        case '\\': emit("\\\\"); break;
        case '\n': emit("\\n"); break;
        case '\r': emit("\\r"); break;
        case '\t': emit("\\t"); break;
        default:
            if (c < 0x20) printf("\\u%04x", c); else fputc(c, stdout);
        }
    }
}

static const char *str_field(CFDictionaryRef d, CFStringRef key) {
    CFTypeRef v = CFDictionaryGetValue(d, key);
    if (!v || CFGetTypeID(v) != CFStringGetTypeID()) return NULL;
    static char buf[1024];
    if (!CFStringGetCString((CFStringRef)v, buf, sizeof buf, kCFStringEncodingUTF8)) return NULL;
    return buf;
}

static int int_field(CFDictionaryRef d, CFStringRef key, int fallback) {
    CFTypeRef v = CFDictionaryGetValue(d, key);
    if (!v || CFGetTypeID(v) != CFNumberGetTypeID()) return fallback;
    int out = fallback;
    CFNumberGetValue((CFNumberRef)v, kCFNumberIntType, &out);
    return out;
}

static int bool_field(CFDictionaryRef d, CFStringRef key, int fallback) {
    CFTypeRef v = CFDictionaryGetValue(d, key);
    if (!v) return fallback;
    if (CFGetTypeID(v) == CFBooleanGetTypeID()) return CFBooleanGetValue((CFBooleanRef)v) ? 1 : 0;
    if (CFGetTypeID(v) == CFNumberGetTypeID()) {
        int out = fallback;
        CFNumberGetValue((CFNumberRef)v, kCFNumberIntType, &out);
        return out;
    }
    return fallback;
}

static double dbl_field(CFDictionaryRef d, CFStringRef key, double fallback) {
    CFTypeRef v = CFDictionaryGetValue(d, key);
    if (!v || CFGetTypeID(v) != CFNumberGetTypeID()) return fallback;
    double out = fallback;
    CFNumberGetValue((CFNumberRef)v, kCFNumberDoubleType, &out);
    return out;
}

int main(int argc, char **argv) {
    int filter[64];
    int nfilter = 0;
    for (int i = 1; i < argc && nfilter < 64; i++) filter[nfilter++] = atoi(argv[i]);

    CFArrayRef list = CGWindowListCopyWindowInfo(kCGWindowListOptionAll, kCGNullWindowID);
    if (!list) { fputs("cg list failed\n", stderr); return 1; }

    emit("[");
    int first = 1;
    CFIndex n = CFArrayGetCount(list);
    for (CFIndex i = 0; i < n; i++) {
        CFDictionaryRef w = CFArrayGetValueAtIndex(list, i);
        int pid = int_field(w, kCGWindowOwnerPID, -1);
        if (nfilter > 0) {
            int hit = 0;
            for (int j = 0; j < nfilter; j++) if (filter[j] == pid) { hit = 1; break; }
            if (!hit) continue;
        }
        CGRect r = CGRectNull;
        CFTypeRef bounds = CFDictionaryGetValue(w, kCGWindowBounds);
        if (bounds && CFGetTypeID(bounds) == CFDictionaryGetTypeID())
            CGRectMakeWithDictionaryRepresentation((CFDictionaryRef)bounds, &r);

        if (!first) emit(",");
        first = 0;
        printf("{\"id\":%d,\"pid\":%d,\"onscreen\":%s,\"layer\":%d,\"alpha\":%.3f,"
               "\"x\":%.1f,\"y\":%.1f,\"w\":%.1f,\"h\":%.1f,\"owner\":\"",
               int_field(w, kCGWindowNumber, -1), pid,
               bool_field(w, kCGWindowIsOnscreen, 0) ? "true" : "false",
               int_field(w, kCGWindowLayer, -9999),
               dbl_field(w, kCGWindowAlpha, -1),
               r.origin.x, r.origin.y, r.size.width, r.size.height);
        json_escape(str_field(w, kCGWindowOwnerName));
        emit("\",\"name\":\"");
        json_escape(str_field(w, kCGWindowName));
        emit("\"}");
    }
    emit("]\n");
    CFRelease(list);
    return 0;
}

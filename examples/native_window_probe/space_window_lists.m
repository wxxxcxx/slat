// Read-only diagnostic: a Space's window list as the window server keeps it.
//
// Answers "does the window server count this surface as one of that Space's
// windows, and on which bits?" That is the fact that separates a system panel
// (Spotlight, Control Center) from a borderless application window — the two
// look identical over Accessibility. See
// docs/research/window-admission-rule-set-2026-09-18.md.
//
// Build and run:
//
//   clang -fobjc-arc -framework Cocoa -framework ApplicationServices \
//         -F /System/Library/PrivateFrameworks -framework SkyLight \
//         -o /tmp/space_window_lists examples/native_window_probe/space_window_lists.m
//
//   /tmp/space_window_lists 1              # every option set, Space 1
//   /tmp/space_window_lists 1 5066 63449   # only these window numbers
//   /tmp/space_window_lists direct 5066 63449
//                                          # ask about these ids with no Space
//                                          # query at all: the parked surfaces of a
//                                          # tabbed window belong to no Space list,
//                                          # so this is the only way to read their
//                                          # parent/attributes/tags/attached list
//
// Option sets, as Spool uses them: 0x2 is the presentation list
// (`presentation_windows_in_workspace`), 0x7 is the membership list including
// minimized windows (`windows_in_workspace`). `attributes` and `tags` are the
// window server's own bits; `found_valid_window()` in src/manager.rs is the same
// judgement Spool already applies to them.

#import <ApplicationServices/ApplicationServices.h>
#import <Cocoa/Cocoa.h>

extern int SLSMainConnectionID(void);
extern CFArrayRef SLSCopyWindowsWithOptionsAndTags(int cid, uint32_t owner, CFArrayRef spaces,
                                                   uint32_t options, uint64_t *set_tags,
                                                   uint64_t *clear_tags);
extern CFTypeRef SLSWindowQueryWindows(int cid, CFArrayRef windows, long count);
extern CFTypeRef SLSWindowQueryResultCopyWindows(CFTypeRef result);
extern bool SLSWindowIteratorAdvance(CFTypeRef iterator);
extern int32_t SLSWindowIteratorGetWindowID(CFTypeRef iterator);
extern int32_t SLSWindowIteratorGetParentID(CFTypeRef iterator);
extern int64_t SLSWindowIteratorGetTags(CFTypeRef iterator);
extern CFTypeRef SLSWindowIteratorCopyAttachedWindows(CFTypeRef iterator);
extern int64_t SLSWindowIteratorGetAttributes(CFTypeRef iterator);

static const uint32_t OPTION_SETS[] = {0x0, 0x1, 0x2, 0x4, 0x7};
static const size_t OPTION_SET_COUNT = sizeof(OPTION_SETS) / sizeof(OPTION_SETS[0]);

static void print_list(int cid, int64_t space, uint32_t options,
                       const int32_t *only, size_t only_count) {
    CFNumberRef number = CFNumberCreate(kCFAllocatorDefault, kCFNumberSInt64Type, &space);
    CFArrayRef spaces = CFArrayCreate(kCFAllocatorDefault, (const void **)&number, 1,
                                      &kCFTypeArrayCallBacks);
    uint64_t set_tags = 0;
    uint64_t clear_tags = 0;
    CFArrayRef list = SLSCopyWindowsWithOptionsAndTags(cid, 0, spaces, options, &set_tags,
                                                       &clear_tags);
    if (!list) {
        printf("options=0x%x space=%lld -> empty\n", options, space);
        return;
    }
    CFIndex count = CFArrayGetCount(list);
    printf("options=0x%x space=%lld -> %ld windows  set_tags=0x%llx clear_tags=0x%llx\n",
           options, space, (long)count, (unsigned long long)set_tags,
           (unsigned long long)clear_tags);
    CFTypeRef query = SLSWindowQueryWindows(cid, list, count);
    CFTypeRef iterator = SLSWindowQueryResultCopyWindows(query);
    while (SLSWindowIteratorAdvance(iterator)) {
        int32_t window_id = SLSWindowIteratorGetWindowID(iterator);
        if (only_count > 0) {
            bool wanted = false;
            for (size_t i = 0; i < only_count; i++) {
                wanted = wanted || only[i] == window_id;
            }
            if (!wanted) {
                continue;
            }
        }
        printf("   wid=%-6d parent=%-4d attributes=0x%-3llx tags=0x%llx\n", window_id,
               SLSWindowIteratorGetParentID(iterator),
               (unsigned long long)SLSWindowIteratorGetAttributes(iterator),
               (unsigned long long)SLSWindowIteratorGetTags(iterator));
    }
}

/// Ask the window server about explicitly listed window ids, without going
/// through a Space membership query. Surfaces the server keeps but presents in
/// no Space (the parked tabs of a tabbed window) are only reachable this way.
static void print_direct(int cid, const int32_t *ids, size_t count) {
    CFMutableArrayRef windows = CFArrayCreateMutable(kCFAllocatorDefault, (CFIndex)count,
                                                     &kCFTypeArrayCallBacks);
    for (size_t i = 0; i < count; i++) {
        CFNumberRef number = CFNumberCreate(kCFAllocatorDefault, kCFNumberSInt32Type, &ids[i]);
        CFArrayAppendValue(windows, number);
        CFRelease(number);
    }
    CFTypeRef query = SLSWindowQueryWindows(cid, windows, (long)count);
    CFTypeRef iterator = SLSWindowQueryResultCopyWindows(query);
    CFIndex seen = 0;
    while (SLSWindowIteratorAdvance(iterator)) {
        printf("   wid=%-6d parent=%-4d attributes=0x%-3llx tags=0x%llx",
               SLSWindowIteratorGetWindowID(iterator), SLSWindowIteratorGetParentID(iterator),
               (unsigned long long)SLSWindowIteratorGetAttributes(iterator),
               (unsigned long long)SLSWindowIteratorGetTags(iterator));
        // The declared return type is a lie: the server answers with another
        // `SLSWindowIterator` (a private type, id 81 here), so the attached set
        // is enumerated with the same iterator calls as the outer list.
        CFTypeRef attached = SLSWindowIteratorCopyAttachedWindows(iterator);
        printf(" attached=[");
        int attached_count = 0;
        if (attached != NULL) {
            while (SLSWindowIteratorAdvance(attached)) {
                printf("%s%d", attached_count++ == 0 ? "" : ",", SLSWindowIteratorGetWindowID(attached));
            }
            CFRelease(attached);
        }
        printf("]/%d\n", attached_count);
        seen++;
    }
    printf("   (%ld of %zu ids answered by the window server)\n", (long)seen, count);
    CFRelease(windows);
}

int main(int argc, const char *argv[]) {
    bool direct = argc > 1 && strcmp(argv[1], "direct") == 0;
    int64_t space = argc > 1 && !direct ? strtoll(argv[1], NULL, 10) : 1;
    int32_t only[64];
    size_t only_count = 0;
    for (int i = 2; i < argc && only_count < 64; i++) {
        only[only_count++] = (int32_t)strtol(argv[i], NULL, 10);
    }
    int cid = SLSMainConnectionID();
    if (argc > 1 && strcmp(argv[1], "direct") == 0) {
        printf("connection=%d direct query, %zu ids\n", cid, only_count);
        print_direct(cid, only, only_count);
        return 0;
    }
    printf("connection=%d space=%lld%s\n", cid, space,
           only_count > 0 ? " (filtered)" : "");
    for (size_t i = 0; i < OPTION_SET_COUNT; i++) {
        print_list(cid, space, OPTION_SETS[i], only, only_count);
    }
    return 0;
}

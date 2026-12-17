// Guest only. Never request TCC permissions or change the configured input sources.
#import <AppKit/AppKit.h>
#import <Carbon/Carbon.h>
#import <sys/sysctl.h>
#import <unistd.h>

static pid_t pid;
static NSString *source;
static CGPoint center;
static uint64_t now(void) { return clock_gettime_nsec_np(CLOCK_UPTIME_RAW); }
static void require(BOOL ok, const char *why) {
    if (!ok) { fprintf(stderr, "BLOCKED %s\n", why); exit(77); }
}

static NSString *current(void) {
    TISInputSourceRef s = TISCopyCurrentKeyboardInputSource();
    require(s != NULL, "input source unknown");
    NSString *name = [(__bridge NSString *)TISGetInputSourceProperty(s, kTISPropertyInputSourceID) copy];
    CFRelease(s);
    return name;
}

static void focus(void) {
    AXUIElementRef sys = AXUIElementCreateSystemWide();
    CFTypeRef app = NULL;
    pid_t front = 0;
    if (AXUIElementCopyAttributeValue(sys, kAXFocusedApplicationAttribute, &app) == kAXErrorSuccess) {
        AXUIElementGetPid((AXUIElementRef)app, &front);
        CFRelease(app);
    }
    CFRelease(sys);
    require(front == pid, "target lost focus");
}

static void post(CGEventRef ev) {
    require(ev != NULL, "CGEvent creation");
    CGEventPost(kCGHIDEventTap, ev);
    CFRelease(ev);
}

static void key(CGKeyCode code, BOOL down, CGEventFlags flags) {
    CGEventRef ev = CGEventCreateKeyboardEvent(NULL, code, down);
    require(ev != NULL, "key creation");
    CGEventSetFlags(ev, flags);
    post(ev);
}

static void tap(CGKeyCode code, CGEventFlags flags) {
    focus();
    if (flags & kCGEventFlagMaskCommand) key(kVK_Command, YES, kCGEventFlagMaskCommand);
    if (flags & kCGEventFlagMaskShift) key(kVK_Shift, YES, flags);
    key(code, YES, flags);
    key(code, NO, flags);
    if (flags & kCGEventFlagMaskShift) key(kVK_Shift, NO, flags & ~kCGEventFlagMaskShift);
    if (flags & kCGEventFlagMaskCommand) key(kVK_Command, NO, 0);
    printf("key %hu %llu %llu\n", code, flags, now());
    usleep(75000);
}

static CGPoint windowCenter(void) {
    AXUIElementRef app = AXUIElementCreateApplication(pid);
    CFTypeRef window = NULL, pos = NULL, size = NULL;
    require(!AXUIElementCopyAttributeValue(app, kAXFocusedWindowAttribute, &window), "window");
    require(!AXUIElementCopyAttributeValue((AXUIElementRef)window, kAXPositionAttribute, &pos), "position");
    require(!AXUIElementCopyAttributeValue((AXUIElementRef)window, kAXSizeAttribute, &size), "size");
    CGPoint p;
    CGSize s;
    require(AXValueGetValue(pos, kAXValueCGPointType, &p) &&
            AXValueGetValue(size, kAXValueCGSizeType, &s), "window bounds");
    CFRelease(size); CFRelease(pos); CFRelease(window); CFRelease(app);
    return CGPointMake(p.x + s.width/2, p.y + s.height/2);
}

static void middle(void) {
    tap(kVK_ANSI_F, kCGEventFlagMaskCommand);
    // Unique case-insensitive "te-feat-03" ends at Unicode scalar 49,943.
    CGKeyCode query[] = {17,14,27,3,14,0,17,27,29,20};
    for (unsigned i = 0; i < sizeof(query)/sizeof(*query); i++) tap(query[i], 0);
    tap(kVK_Return, 0);
    tap(kVK_Escape, 0);
    tap(kVK_RightArrow, 0); // collapse to match end
    for (int i = 0; i < 57; i++) {
        focus();
        key(kVK_RightArrow, YES, 0);
        key(kVK_RightArrow, NO, 0);
        usleep(20000);
    }
}

// After the timing window, verify actual viewport motion by selecting the prefix
// at the window centre. The controller compares it with the original corpus.
static void viewport(void) {
    focus();
    post(CGEventCreateMouseEvent(NULL, kCGEventLeftMouseDown, center, 0));
    post(CGEventCreateMouseEvent(NULL, kCGEventLeftMouseUp, center, 0));
    usleep(150000);
    tap(kVK_UpArrow, kCGEventFlagMaskCommand | kCGEventFlagMaskShift);
    NSPasteboard *pb = NSPasteboard.generalPasteboard;
    NSInteger old = pb.changeCount;
    tap(kVK_ANSI_C, kCGEventFlagMaskCommand);
    usleep(300000);
    require(pb.changeCount != old, "no copied prefix");
    NSString *prefix = [pb stringForType:NSPasteboardTypeString];
    NSString *doc = [NSString stringWithContentsOfFile:@"initial.md" encoding:NSUTF8StringEncoding error:NULL];
    require(prefix.length > 0 && [doc hasPrefix:prefix], "unexpected copied prefix");
    printf("prefix_bytes %lu\n", [prefix lengthOfBytesUsingEncoding:NSUTF8StringEncoding]);
}

static void latency(NSString *name) {
    BOOL wheel = [name isEqual:@"wheel"], idle = [name isEqual:@"idle"];
    unsigned count = idle ? 10 : 120;
    middle();
    if (wheel) {
        center = windowCenter();
        post(CGEventCreateMouseEvent(NULL, kCGEventMouseMoved, center, 0));
    }
    usleep(600000);
    uint64_t from = now(), stamps[120];
    for (unsigned i = 0; i < count; i++) {
        uint64_t due = idle ? now() + 3000000000ULL : from + i * 40000000ULL;
        uint64_t t;
        while ((t = now()) < due) usleep((useconds_t)((due-t+999)/1000));
        focus();
        stamps[i] = now();
        if (wheel) {
            CGEventRef ev = CGEventCreateScrollWheelEvent(NULL, kCGScrollEventUnitLine, 1, -1);
            require(ev != NULL, "scroll event");
            CGEventSetLocation(ev, center);
            post(ev);
        } else {
            key(kVK_ANSI_X, YES, 0);
            key(kVK_ANSI_X, NO, 0);
        }
    }
    usleep(1500000);
    focus();
    require([source isEqual:current()], "source changed");
    printf("window %llu %llu\ninjected", from, now());
    for (unsigned i = 0; i < count; i++) printf(" %llu", stamps[i]);
    puts("");
    require(!kill(pid, SIGUSR1), "flush");
    for (int i = 0; i < 100 && access("latency.txt", F_OK); i++) usleep(50000);
    require(!access("latency.txt", F_OK), "missing recording");
    if (wheel) viewport();
}

static void capture(NSString *file) {
    usleep(500000);
    focus();
    if (!CGPreflightScreenCaptureAccess()) { puts("BLOCKED screen capture"); return; }
    NSTask *task = [NSTask new];
    task.executableURL = [NSURL fileURLWithPath:@"/usr/sbin/screencapture"];
    task.arguments = @[@"-x", file];
    require([task launchAndReturnError:nil], "screencapture launch");
    [task waitUntilExit];
    printf("capture %s exit=%d\n", file.UTF8String, task.terminationStatus);
}

static void ime(NSString *name) {
    if ([name isEqual:@"accent"]) {
        focus();
        key(kVK_ANSI_E, YES, 0);
        usleep(1250000);
        key(kVK_ANSI_E, NO, 0);
        capture(@"accent.png");
        tap(kVK_ANSI_2, 0);
        return;
    }
    tap(kVK_DownArrow, kCGEventFlagMaskCommand);
    if ([name isEqual:@"selection"] || [name isEqual:@"unicode"])
        tap(kVK_LeftArrow, kCGEventFlagMaskCommand | kCGEventFlagMaskShift);
    require([current() isEqual:source], "unexpected source before Pinyin");
    for (NSNumber *k in @[@45,@34,@4,@0,@31]) tap(k.unsignedShortValue, 0); // nihao
    capture(@"preedit.png");
    if ([name isEqual:@"edit"]) {
        tap(kVK_LeftArrow, 0);
        tap(kVK_RightArrow, 0);
        tap(kVK_Delete, 0);
        capture(@"backspace.png");
        tap(kVK_ANSI_O, 0);
    }
    tap([name isEqual:@"cancel"] ? kVK_Escape : kVK_Space, 0);
    usleep(500000);
    if ([name isEqual:@"undo"]) {
        if (access("note/note.md", F_OK) == 0) {
            tap(kVK_ANSI_S, kCGEventFlagMaskCommand);
            usleep(800000);
            require([[NSFileManager defaultManager] copyItemAtPath:@"note/note.md"
                toPath:@"committed.md" error:NULL], "save before undo");
        }
        tap(kVK_ANSI_Z, kCGEventFlagMaskCommand);
    }
}

int main(int argc, char **argv) {
    @autoreleasepool {
        int vm = 0;
        size_t len = sizeof vm;
        require(!sysctlbyname("kern.hv_vmm_present", &vm, &len, NULL, 0) && vm == 1, "VM only");
        setbuf(stdout, NULL);
        [NSApplication sharedApplication];
        NSScreen *screen = NSScreen.mainScreen;
        printf("points %.0f %.0f scale %.2f maxFPS %ld AX %d post %d screen %d source %s\n",
            screen.frame.size.width, screen.frame.size.height, screen.backingScaleFactor,
            screen.maximumFramesPerSecond, AXIsProcessTrusted(), CGPreflightPostEventAccess(),
            CGPreflightScreenCaptureAccess(), current().UTF8String);
        if (argc == 1) return 0;
        require(argc == 4 && AXIsProcessTrusted() && CGPreflightPostEventAccess(), "pid case source / permissions");
        pid = atoi(argv[1]);
        NSString *name = [NSString stringWithUTF8String:argv[2]];
        source = [NSString stringWithUTF8String:argv[3]];
        require(pid > 1, "invalid pid");
        NSRunningApplication *app = [NSRunningApplication runningApplicationWithProcessIdentifier:pid];
        require([app activateWithOptions:0], "activation");
        usleep(400000);
        focus();
        require([source isEqual:current()], "select requested enabled source in guest");
        if ([@[@"typing", @"wheel", @"idle"] containsObject:name]) latency(name);
        else ime(name);
        usleep(750000);
        focus();
    }
}

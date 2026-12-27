// Guest only. Never request TCC permissions or change the configured input sources.
#import <AppKit/AppKit.h>
#import <Carbon/Carbon.h>
#import <sys/sysctl.h>
#import <unistd.h>

static pid_t pid;
static NSString *source;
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
    require([source isEqual:current()], "source changed");
    if (flags & kCGEventFlagMaskCommand) key(kVK_Command, YES, kCGEventFlagMaskCommand);
    if (flags & kCGEventFlagMaskShift) key(kVK_Shift, YES, flags);
    key(code, YES, flags);
    key(code, NO, flags);
    if (flags & kCGEventFlagMaskShift) key(kVK_Shift, NO, flags & ~kCGEventFlagMaskShift);
    if (flags & kCGEventFlagMaskCommand) key(kVK_Command, NO, 0);
    printf("key %hu\n", code);
    usleep(75000);
}


static void capture(void) {
    focus();
    NSTask *task = [NSTask new];
    task.executableURL = [NSURL fileURLWithPath:@"/usr/sbin/screencapture"];
    task.arguments = @[@"-x", @"preedit.png"];
    require([task launchAndReturnError:nil], "capture failed");
    [task waitUntilExit];
    require(task.terminationStatus == 0, "capture failed");
}

int main(int argc, char **argv) {
    @autoreleasepool {
        int vm = 0;
        size_t length = sizeof vm;
        require(!sysctlbyname("kern.hv_vmm_present", &vm, &length, NULL, 0) && vm == 1, "VM only");
        setbuf(stdout, NULL);
        [NSApplication sharedApplication];
        NSScreen *screen = NSScreen.mainScreen;
        printf("points %.0f %.0f scale %.2f AX %d post %d screen %d source %s\n",
            screen.frame.size.width, screen.frame.size.height, screen.backingScaleFactor,
            AXIsProcessTrusted(), CGPreflightPostEventAccess(),
            CGPreflightScreenCaptureAccess(), current().UTF8String);
        require(screen && AXIsProcessTrusted() && CGPreflightPostEventAccess() &&
                CGPreflightScreenCaptureAccess(), "check screen and guest permissions");
        require(argc == 2 || argc == 5, "source or source pid case mode required");
        source = [NSString stringWithUTF8String:argv[1]];
        require([source isEqual:current()], "select the requested input source");
        if (argc == 2) return 0;
        pid = atoi(argv[2]);
        require(pid > 1, "invalid pid");
        NSString *name = [NSString stringWithUTF8String:argv[3]];
        NSRunningApplication *app = [NSRunningApplication runningApplicationWithProcessIdentifier:pid];
        require([app.executableURL.lastPathComponent isEqual:@"deve-desktop"], "wrong application");
        require([app activateWithOptions:0], "activation");
        for (int n = 0; n < 100 && !app.active; n++) usleep(50000);
        focus();
        require([source isEqual:current()], "unexpected source after activation");
        if (!strcmp(argv[4],"hand")) return 0;
        if ([name isEqual:@"accent"]) {
            key(kVK_ANSI_E, YES, 0);
            usleep(1250000);
            key(kVK_ANSI_E, NO, 0);
            capture();
            tap(kVK_ANSI_2, 0);
        } else {
            for (NSNumber *k in @[@45,@34,@4,@0,@31]) {
                tap(k.unsignedShortValue, 0);
                if ([name isEqual:@"quit"] && k.intValue == 4) return 0;
            }
            capture();
            if ([name isEqual:@"edit"]) {
                tap(kVK_LeftArrow, 0);
                tap(kVK_RightArrow, 0);
                tap(kVK_Delete, 0);
                tap(kVK_ANSI_O, 0);
            }
            tap([name isEqual:@"cancel"] ? kVK_Escape :
                [name isEqual:@"digit"] ? kVK_ANSI_1 :
                [name isEqual:@"return"] ? kVK_Return : kVK_Space, 0);
        }
        tap(kVK_ANSI_Q, kCGEventFlagMaskCommand);
    }
}

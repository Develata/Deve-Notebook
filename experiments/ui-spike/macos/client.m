// A real NSTextInputClient. Delegate storage, composition and undo to NSTextView.
// Only the separate negative control displaces the requested candidate position.
#import <AppKit/AppKit.h>
#import <sys/sysctl.h>

static BOOL bad;
static NSString *R(NSRange r) {
    return r.location == NSNotFound ? [NSString stringWithFormat:@"NF+%lu", r.length]
                                    : NSStringFromRange(r);
}
static NSString *plain(id value) {
    return [value isKindOfClass:NSAttributedString.class] ? [value string] : value;
}
#define LOG(fmt, ...) fprintf(stderr, "%llu %s\n", clock_gettime_nsec_np(CLOCK_UPTIME_RAW), \
    [[NSString stringWithFormat:(fmt), ##__VA_ARGS__] UTF8String])

@interface Client : NSTextView <NSTextInputClient>
@end
@implementation Client
- (void)snapshot {
    LOG(@"state text=%@ selected=%@ marked=%@", self.string, R([super selectedRange]), R([super markedRange]));
}
- (void)keyDown:(NSEvent *)event {
    LOG(@"keyDown %hu repeat=%d source=%@", event.keyCode, event.isARepeat, self.inputContext.selectedKeyboardInputSource);
    [super keyDown:event];
    [self snapshot];
}
- (void)doCommandBySelector:(SEL)selector {
    LOG(@"command %@", NSStringFromSelector(selector));
    [super doCommandBySelector:selector];
}
- (void)setMarkedText:(id)s selectedRange:(NSRange)sel replacementRange:(NSRange)rep {
    LOG(@"setMarkedText [%@] selected=%@ replacement=%@", plain(s), R(sel), R(rep));
    [super setMarkedText:s selectedRange:sel replacementRange:rep];
    [self snapshot];
}
- (void)insertText:(id)s replacementRange:(NSRange)rep {
    LOG(@"insertText [%@] replacement=%@", plain(s), R(rep));
    [super insertText:s replacementRange:rep];
    [self snapshot];
}
- (void)unmarkText {
    LOG(@"unmarkText");
    [super unmarkText];
    [self snapshot];
}
- (NSRange)selectedRange {
    NSRange r = [super selectedRange];
    LOG(@"selectedRange %@", R(r));
    return r;
}
- (NSRange)markedRange {
    NSRange r = [super markedRange];
    LOG(@"markedRange %@", R(r));
    return r;
}
- (BOOL)hasMarkedText {
    BOOL value = [super hasMarkedText];
    LOG(@"hasMarkedText %d", value);
    return value;
}
- (NSArray *)validAttributesForMarkedText {
    NSArray *a = [super validAttributesForMarkedText];
    LOG(@"validAttributesForMarkedText %@", a);
    return a;
}
- (NSAttributedString *)attributedSubstringForProposedRange:(NSRange)r actualRange:(NSRangePointer)p {
    NSRange actual = NSMakeRange(NSNotFound, 0);
    NSAttributedString *s = [super attributedSubstringForProposedRange:r actualRange:&actual];
    if (p) *p = actual;
    LOG(@"substring %@ actual=%@ [%@]", R(r), R(actual), s.string);
    return s;
}
- (NSRect)firstRectForCharacterRange:(NSRange)r actualRange:(NSRangePointer)p {
    NSRange actual = NSMakeRange(NSNotFound, 0);
    NSRect rect = [super firstRectForCharacterRange:r actualRange:&actual];
    if (p) *p = actual;
    NSRect out = bad ? NSOffsetRect(rect, 380, -180) : rect;
    LOG(@"firstRect %@ actual=%@ caret=%@ returned=%@", R(r), R(actual),
        NSStringFromRect(rect), NSStringFromRect(out));
    return out;
}
- (NSUInteger)characterIndexForPoint:(NSPoint)p {
    NSUInteger i = [super characterIndexForPoint:p];
    LOG(@"characterIndexForPoint %@ %lu", NSStringFromPoint(p), i);
    return i;
}
@end

int main(int argc, char **argv) {
    @autoreleasepool {
        int vm = 0;
        size_t n = sizeof vm;
        if (sysctlbyname("kern.hv_vmm_present", &vm, &n, NULL, 0) || vm != 1) return 77;
        if (argc != 3) return 64;
        bad = !strcmp(argv[1], "bad");
        [NSApplication sharedApplication];
        [NSApp setActivationPolicy:NSApplicationActivationPolicyRegular];
        NSMenu *menu = [NSMenu new];
        NSMenuItem *item = [menu addItemWithTitle:@"Edit" action:NULL keyEquivalent:@""];
        item.submenu = [[NSMenu alloc] initWithTitle:@"Edit"];
        [item.submenu addItemWithTitle:@"Undo" action:@selector(undo:) keyEquivalent:@"z"];
        NSApp.mainMenu = menu;
        NSRect area = NSMakeRect(0, 0, 640, 320);
        NSWindow *window = [[NSWindow alloc] initWithContentRect:area
            styleMask:NSWindowStyleMaskTitled backing:NSBackingStoreBuffered defer:NO];
        window.title = bad ? @"Control B" : @"Control A";
        Client *view = [[Client alloc] initWithFrame:area];
        view.font = [NSFont systemFontOfSize:24];
        view.textContainerInset = NSMakeSize(32, 40);
        view.string = [NSString stringWithUTF8String:argv[2]];
        view.allowsUndo = YES;
        window.contentView = view;
        [window center];
        [window makeKeyAndOrderFront:nil];
        [window makeFirstResponder:view];
        [view setSelectedRange:NSMakeRange(view.string.length, 0)];
        [view snapshot];
        [NSApp activate];
        [NSApp run];
    }
}

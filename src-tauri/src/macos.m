#include <stdbool.h>
#import <AppKit/AppKit.h>
#import <AVFoundation/AVFoundation.h>
#import <ApplicationServices/ApplicationServices.h>
#import <objc/message.h>
#import <objc/runtime.h>

int conch_microphone_status(void) {
    return (int)[AVCaptureDevice authorizationStatusForMediaType:AVMediaTypeAudio];
}
int conch_request_microphone(void) {
    if (conch_microphone_status() != AVAuthorizationStatusNotDetermined) return conch_microphone_status();
    dispatch_semaphore_t completed = dispatch_semaphore_create(0);
    [AVCaptureDevice requestAccessForMediaType:AVMediaTypeAudio completionHandler:^(BOOL granted) { (void)granted; dispatch_semaphore_signal(completed); }];
    dispatch_semaphore_wait(completed, dispatch_time(DISPATCH_TIME_NOW, 45 * NSEC_PER_SEC));
    return conch_microphone_status();
}
void conch_request_accessibility(void) {
    AXIsProcessTrustedWithOptions((__bridge CFDictionaryRef)@{(__bridge NSString *)kAXTrustedCheckOptionPrompt: @YES});
    [[NSWorkspace sharedWorkspace] openURL:[NSURL URLWithString:@"x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"]];
}
void conch_open_microphone_settings(void) {
    [[NSWorkspace sharedWorkspace] openURL:[NSURL URLWithString:@"x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone"]];
}
int conch_frontmost_pid(void) {
    NSRunningApplication *application = NSWorkspace.sharedWorkspace.frontmostApplication;
    return application ? application.processIdentifier : -1;
}
void conch_frontmost_name(char *buffer, int size) {
    NSString *name = NSWorkspace.sharedWorkspace.frontmostApplication.localizedName;
    if (size > 0) buffer[0] = 0;
    if (name) [name getCString:buffer maxLength:size encoding:NSUTF8StringEncoding];
}
void conch_bundle_path(int pid, char *buffer, int size) {
    NSString *path = [NSRunningApplication runningApplicationWithProcessIdentifier:pid].bundleURL.path;
    if (size > 0) buffer[0] = 0;
    if (path) [path getCString:buffer maxLength:size encoding:NSUTF8StringEncoding];
}
void conch_overlay_visibility(void *window, bool visible) {
    NSWindow *panel = (__bridge NSWindow *)window;
    panel.ignoresMouseEvents = YES;
    panel.level = NSFloatingWindowLevel;
    panel.collectionBehavior = NSWindowCollectionBehaviorCanJoinAllSpaces | NSWindowCollectionBehaviorFullScreenAuxiliary;
    // The indicator is a pill: clear the window and round its content view.
    panel.opaque = NO;
    panel.backgroundColor = NSColor.clearColor;
    panel.hasShadow = NO;
    NSView *content = panel.contentView;
    content.wantsLayer = YES;
    content.layer.cornerRadius = NSHeight(content.bounds) / 2.0;
    content.layer.masksToBounds = YES;
    if (visible) [panel orderFrontRegardless]; else [panel orderOut:nil];
}

// Lets the indicator take clicks while it lists profiles. Clicks must not
// activate Conch, or the app being dictated into loses its focused field.
void conch_overlay_interactive(void *window, bool interactive) {
    NSWindow *panel = (__bridge NSWindow *)window;
    panel.ignoresMouseEvents = !interactive;
    SEL prevents = NSSelectorFromString(@"_setPreventsActivation:");
    if ([panel respondsToSelector:prevents]) {
        ((void (*)(id, SEL, BOOL))objc_msgSend)(panel, prevents, interactive);
    }
}
// Activates the application with `pid` again when Conch became active.
void conch_return_focus(int pid) {
    if (pid <= 0 || !NSApp.isActive) return;
    [[NSRunningApplication runningApplicationWithProcessIdentifier:pid] activateWithOptions:0];
}

int conch_overlay_focus_test(void) {
    @autoreleasepool {
        NSApplication *application = [NSApplication sharedApplication];
        [application setActivationPolicy:NSApplicationActivationPolicyAccessory];
        pid_t before = NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier;
        NSWindow *panel = [[NSWindow alloc] initWithContentRect:NSMakeRect(50, 50, 320, 68) styleMask:NSWindowStyleMaskBorderless backing:NSBackingStoreBuffered defer:NO];
        panel.releasedWhenClosed = NO;
        conch_overlay_visibility((__bridge void *)panel, true);
        [[NSRunLoop currentRunLoop] runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.15]];
        pid_t after = NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier;
        BOOL passed = before == after && !panel.isKeyWindow && panel.ignoresMouseEvents && panel.isVisible;
        conch_overlay_visibility((__bridge void *)panel, false);
        [panel close];
        return passed ? 0 : 1;
    }
}

// The computer use widget. It takes the keyboard without activating Conch, so the app in
// front stays in front.
@interface ConchWidget : NSPanel
@end
@implementation ConchWidget
- (BOOL)canBecomeKeyWindow { return YES; }
- (BOOL)canBecomeMainWindow { return NO; }
@end
static NSView *conch_web_view(NSView *view) {
    if ([view isKindOfClass:NSClassFromString(@"WKWebView")]) return view;
    for (NSView *child in view.subviews) {
        NSView *found = conch_web_view(child);
        if (found) return found;
    }
    return nil;
}
static void conch_widget_place(NSWindow *panel, NSRect frame, NSScreen *screen) {
    NSRect area = NSInsetRect(screen.visibleFrame, 8, 8);
    frame.size.height = MIN(NSHeight(frame), NSHeight(area));
    frame.origin.x = MAX(NSMinX(area), MIN(NSMinX(frame), NSMaxX(area) - NSWidth(frame)));
    frame.origin.y = MAX(NSMinY(area), MIN(NSMinY(frame), NSMaxY(area) - NSHeight(frame)));
    [panel setFrame:frame display:YES];
}
void conch_widget_setup(void *window) {
    NSWindow *panel = (__bridge NSWindow *)window;
    // The window library makes an NSWindow. Only a panel can be key in an inactive app.
    object_setClass(panel, ConchWidget.class);
    panel.styleMask |= NSWindowStyleMaskNonactivatingPanel;
    // The style alone has no effect on a window that already exists.
    SEL prevents = NSSelectorFromString(@"_setPreventsActivation:");
    if ([panel respondsToSelector:prevents]) {
        ((void (*)(id, SEL, BOOL))objc_msgSend)(panel, prevents, YES);
    }
    panel.hidesOnDeactivate = NO;
    panel.level = NSFloatingWindowLevel;
    panel.collectionBehavior = NSWindowCollectionBehaviorCanJoinAllSpaces | NSWindowCollectionBehaviorFullScreenAuxiliary;
    panel.opaque = NO;
    panel.backgroundColor = NSColor.clearColor;
    panel.hasShadow = YES;
    NSView *content = panel.contentView;
    content.wantsLayer = YES;
    content.layer.cornerRadius = 16;
    content.layer.masksToBounds = YES;
}
void conch_widget_show(void *window, bool typing) {
    NSWindow *panel = (__bridge NSWindow *)window;
    if (!panel.isVisible) {
        NSScreen *screen = NSScreen.mainScreen;
        for (NSScreen *each in NSScreen.screens) {
            if (NSMouseInRect(NSEvent.mouseLocation, each.frame, NO)) screen = each;
        }
        NSRect frame = panel.frame, area = screen.visibleFrame;
        frame.origin = NSMakePoint(NSMaxX(area) - NSWidth(frame) - 24, NSMinY(area) + 24);
        conch_widget_place(panel, frame, screen);
    }
    if (!typing) {
        [panel orderFrontRegardless];
        return;
    }
    [panel makeKeyAndOrderFront:nil];
    [panel makeFirstResponder:conch_web_view(panel.contentView)];
}
// Gives the keyboard back to the app in front and stays on screen.
bool conch_widget_yield(void *window) {
    NSWindow *panel = (__bridge NSWindow *)window;
    if (!panel.isKeyWindow) return false;
    [panel orderOut:nil];
    [panel orderFrontRegardless];
    return true;
}
void conch_widget_hide(void *window) {
    [(__bridge NSWindow *)window orderOut:nil];
}
void conch_widget_fit(void *window, double height) {
    NSWindow *panel = (__bridge NSWindow *)window;
    NSRect frame = panel.frame;
    if (NSHeight(frame) == height) return;
    frame.size.height = height;
    conch_widget_place(panel, frame, panel.screen ?: NSScreen.mainScreen);
    [panel invalidateShadow];
}

int conch_screen_geometry(double *values) {
    NSScreen *screen = NSScreen.screens.firstObject;
    if (!screen) return 1;
    NSRect frame = screen.frame, visible = screen.visibleFrame;
    double geometry[] = {frame.origin.x, frame.origin.y, frame.size.width, frame.size.height, visible.origin.x, visible.origin.y, visible.size.width, visible.size.height, screen.backingScaleFactor};
    memcpy(values, geometry, sizeof(geometry));
    return 0;
}
int conch_overlay_bounds_test(double x, double y, double width, double height) {
    @autoreleasepool {
        NSScreen *screen = NSScreen.screens.firstObject;
        if (!screen) return 1;
        double scale = screen.backingScaleFactor;
        NSRect frame = NSMakeRect(screen.frame.origin.x + x / scale, NSMaxY(screen.frame) - (y + height) / scale, width / scale, height / scale);
        pid_t before = NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier;
        NSWindow *panel = [[NSWindow alloc] initWithContentRect:frame styleMask:NSWindowStyleMaskBorderless backing:NSBackingStoreBuffered defer:NO];
        panel.releasedWhenClosed = NO;
        conch_overlay_visibility((__bridge void *)panel, true);
        [[NSRunLoop currentRunLoop] runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.15]];
        BOOL passed = NSContainsRect(screen.visibleFrame, panel.frame) && NSMinY(panel.frame) >= NSMinY(screen.visibleFrame) + 23.5 && !panel.isKeyWindow && before == NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier;
        conch_overlay_visibility((__bridge void *)panel, false);
        [panel close];
        return passed ? 0 : 1;
    }
}

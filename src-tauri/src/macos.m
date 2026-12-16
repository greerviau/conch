#include <stdbool.h>
#import <AppKit/AppKit.h>
#import <AVFoundation/AVFoundation.h>
#import <ApplicationServices/ApplicationServices.h>
#import <AudioToolbox/AudioToolbox.h>
#import <CoreAudio/CoreAudio.h>
#import <CoreImage/CoreImage.h>
#import <CoreMedia/CoreMedia.h>
#import <QuartzCore/QuartzCore.h>
#import <dlfcn.h>
#import <libproc.h>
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
// While a picture of the screen is taken, what Conch shows stays clear. Each window keeps
// whether it shows after that.
static bool conch_veil_on;
static bool conch_veil_marks;
static char conch_veiled;
static bool conch_veils(NSWindow *window);
// Fades a window in or out. One that comes back while it fades out stays. It takes no clicks
// while it goes, and its owner decides about them when it comes.
static char conch_fade_out;
static void conch_fade(NSWindow *window, bool visible) {
    static char conch_fade_turn;
    NSNumber *turn = @([objc_getAssociatedObject(window, &conch_fade_turn) integerValue] + 1);
    objc_setAssociatedObject(window, &conch_fade_turn, turn, OBJC_ASSOCIATION_RETAIN);
    objc_setAssociatedObject(window, &conch_fade_out, visible ? nil : @YES, OBJC_ASSOCIATION_RETAIN);
    if (visible) {
        if (!window.isVisible) window.alphaValue = 0;
        [window orderFrontRegardless];
    } else {
        window.ignoresMouseEvents = YES;
    }
    if (conch_veils(window)) {
        objc_setAssociatedObject(window, &conch_veiled, @(visible), OBJC_ASSOCIATION_RETAIN);
        return;
    }
    [NSAnimationContext runAnimationGroup:^(NSAnimationContext *context) {
        context.duration = visible ? 0.16 : 0.2;
        window.animator.alphaValue = visible ? 1 : 0;
    } completionHandler:^{
        bool last = [turn isEqual:objc_getAssociatedObject(window, &conch_fade_turn)];
        if (!visible && last) [window orderOut:nil];
    }];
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
    conch_fade(panel, visible);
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
    // Giving the keyboard back takes the window off the screen and puts it there again. The
    // animation that macOS shows for that would make it blink, and sometimes it stays away.
    panel.animationBehavior = NSWindowAnimationBehaviorNone;
    // The page draws the shape, because its close button lies on the corner.
    [conch_web_view(panel.contentView) setValue:@NO forKey:@"drawsBackground"];
}
bool conch_widget_shown(void *window) {
    NSWindow *panel = (__bridge NSWindow *)window;
    return panel.isVisible && !objc_getAssociatedObject(panel, &conch_fade_out);
}
// Whether a window covers its whole screen. Both count from the top left. `notch` is the height
// beside the camera, where a window in full screen has no place, and `menu` tells whether the
// screen shows the menu bar.
bool conch_covers(const double window[4], const double screen[4], double notch, bool menu) {
    const double slack = 1;
    bool wide = fabs(window[0] - screen[0]) < slack && fabs(window[2] - screen[2]) < slack;
    bool low = fabs(window[1] + window[3] - screen[1] - screen[3]) < slack;
    double gap = window[1] - screen[1];
    return wide && low && (fabs(gap) < slack || (!menu && notch > 0 && fabs(gap - notch) < slack));
}
// Whether the app in front fills the screen that its window is on.
bool conch_full_screen(void) {
    @autoreleasepool {
        pid_t front = NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier;
        NSArray *windows = CFBridgingRelease(CGWindowListCopyWindowInfo(kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements, kCGNullWindowID));
        double top = NSMaxY(NSScreen.screens.firstObject.frame);
        for (NSScreen *screen in NSScreen.screens) {
            NSRect frame = screen.frame;
            CGRect area = CGRectMake(NSMinX(frame), top - NSMaxY(frame), NSWidth(frame), NSHeight(frame));
            bool menu = false;
            for (NSDictionary *window in windows) {
                CGRect bounds;
                if ([window[(id)kCGWindowLayer] intValue] != CGWindowLevelForKey(kCGMainMenuWindowLevelKey)) continue;
                if (!CGRectMakeWithDictionaryRepresentation((CFDictionaryRef)window[(id)kCGWindowBounds], &bounds)) continue;
                menu = menu || CGRectIntersectsRect(bounds, area);
            }
            for (NSDictionary *window in windows) {
                CGRect bounds;
                if ([window[(id)kCGWindowLayer] intValue] != 0 || [window[(id)kCGWindowOwnerPID] intValue] != front) continue;
                if (!CGRectMakeWithDictionaryRepresentation((CFDictionaryRef)window[(id)kCGWindowBounds], &bounds)) continue;
                double values[] = {CGRectGetMinX(bounds), CGRectGetMinY(bounds), CGRectGetWidth(bounds), CGRectGetHeight(bounds)};
                double all[] = {CGRectGetMinX(area), CGRectGetMinY(area), CGRectGetWidth(area), CGRectGetHeight(area)};
                double notch = 0;
                if (@available(macOS 12.0, *)) notch = screen.safeAreaInsets.top;
                if (conch_covers(values, all, notch, menu)) return true;
            }
        }
        return false;
    }
}
// The side of the screen where the widget opened: 1 at the top or right, 0 in the middle, -1 at
// the bottom or left.
static int conch_widget_row = -1, conch_widget_column = 1;
// Where a widget of `size` opens in `area`, with the column from left to right and the row from
// bottom to top, each from -1 to 1. Positions count from the bottom left.
void conch_widget_origin(const double area[4], const double size[2], int column, int row, double origin[2]) {
    const int place[2] = {column, row};
    for (int i = 0; i < 2; i++) {
        double room = (area[i + 2] - size[i]) / 2;
        origin[i] = area[i] + room + place[i] * (room - 24);
    }
}
// The lower or left edge of the widget after a change of its height or width.
double conch_widget_grown(double edge, double before, double after, int side) {
    return edge + (before - after) * (side + 1) / 2;
}
void conch_widget_show(void *window, bool typing, int column, int row) {
    NSWindow *panel = (__bridge NSWindow *)window;
    if (!panel.isVisible) {
        NSScreen *screen = NSScreen.mainScreen;
        for (NSScreen *each in NSScreen.screens) {
            if (NSMouseInRect(NSEvent.mouseLocation, each.frame, NO)) screen = each;
        }
        NSRect frame = panel.frame, area = screen.visibleFrame;
        double origin[2];
        conch_widget_origin((double[]){NSMinX(area), NSMinY(area), NSWidth(area), NSHeight(area)}, (double[]){NSWidth(frame), NSHeight(frame)}, column, row, origin);
        frame.origin = NSMakePoint(origin[0], origin[1]);
        conch_widget_row = row;
        conch_widget_column = column;
        conch_widget_place(panel, frame, screen);
    }
    panel.ignoresMouseEvents = NO;
    conch_fade(panel, true);
    if (!typing) return;
    [panel makeKeyWindow];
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
    NSWindow *panel = (__bridge NSWindow *)window;
    if (!panel.isVisible) return;
    // What the user types while it fades is for the app in front.
    conch_widget_yield(window);
    conch_fade(panel, false);
}
void conch_widget_fit(void *window, double width, double height) {
    NSWindow *panel = (__bridge NSWindow *)window;
    NSRect frame = panel.frame;
    if (NSHeight(frame) == height && NSWidth(frame) == width) return;
    frame.origin.x = conch_widget_grown(NSMinX(frame), NSWidth(frame), width, conch_widget_column);
    frame.size.width = width;
    frame.origin.y = conch_widget_grown(NSMinY(frame), NSHeight(frame), height, conch_widget_row);
    frame.size.height = height;
    conch_widget_place(panel, frame, panel.screen ?: NSScreen.mainScreen);
    // The shadow follows the shape that the page has drawn, which takes a moment.
    [panel invalidateShadow];
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 80 * NSEC_PER_MSEC), dispatch_get_main_queue(), ^{
        [panel invalidateShadow];
    });
}

// Presses a key such as Play on the keyboard, which macOS gives to the app that plays.
void conch_media_key(int key) {
    @autoreleasepool {
        for (int down = 1; down >= 0; down--) {
            NSEvent *event = [NSEvent otherEventWithType:NSEventTypeSystemDefined location:NSZeroPoint modifierFlags:down ? 0xa00 : 0xb00 timestamp:0 windowNumber:0 context:nil subtype:8 data1:(key << 16) | ((down ? 0xa : 0xb) << 8) data2:-1];
            CGEventPost(kCGHIDEventTap, event.CGEvent);
        }
    }
}
// The name of the app that a process belongs to. A browser plays sound in a helper inside of its
// own bundle, and an app made of web pages in a process of macOS that answers to the app. Whoever
// is responsible comes second, because for an app started in a terminal that is the terminal.
static NSString *conch_process_app(pid_t pid) {
    static pid_t (*responsible)(pid_t);
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        responsible = dlsym(RTLD_DEFAULT, "responsibility_get_pid_responsible_for_pid");
    });
    pid_t owners[] = {pid, responsible ? responsible(pid) : pid};
    for (int i = 0; i < 2; i++) {
        char path[PROC_PIDPATHINFO_MAXSIZE] = {0};
        if (proc_pidpath(owners[i], path, sizeof path) <= 0) continue;
        NSString *program = @(path);
        NSRange bundle = [program rangeOfString:@".app/"];
        if (bundle.location == NSNotFound) continue;
        NSString *app = [program substringToIndex:NSMaxRange(bundle) - 1];
        NSString *shown = [NSFileManager.defaultManager displayNameAtPath:app];
        return [shown hasSuffix:@".app"] ? shown.stringByDeletingPathExtension : shown;
    }
    char name[256] = {0};
    proc_name(pid, name, sizeof name);
    return @(name) ?: @"";
}
// Writes the names of the other apps that play sound, one on each line. Returns false when macOS
// does not tell.
// The name that macOS shows for the app that opens this address.
bool conch_url_app(const char *address, char *name, size_t size) {
    @autoreleasepool {
        name[0] = 0;
        NSURL *url = [NSURL URLWithString:@(address)];
        NSURL *app = url ? [NSWorkspace.sharedWorkspace URLForApplicationToOpenURL:url] : nil;
        if (!app) return false;
        NSString *shown = [NSFileManager.defaultManager displayNameAtPath:app.path];
        if ([shown hasSuffix:@".app"]) shown = shown.stringByDeletingPathExtension;
        return [shown getCString:name maxLength:size encoding:NSUTF8StringEncoding];
    }
}

bool conch_media_players(char *names, size_t size) {
    @autoreleasepool {
        names[0] = 0;
        if (@available(macOS 14.4, *)) {
            AudioObjectPropertyAddress address = {kAudioHardwarePropertyProcessObjectList, kAudioObjectPropertyScopeGlobal, kAudioObjectPropertyElementMain};
            UInt32 bytes = 0;
            if (AudioObjectGetPropertyDataSize(kAudioObjectSystemObject, &address, 0, NULL, &bytes)) return false;
            NSMutableData *list = [NSMutableData dataWithLength:bytes];
            if (AudioObjectGetPropertyData(kAudioObjectSystemObject, &address, 0, NULL, &bytes, list.mutableBytes)) return false;
            const AudioObjectID *processes = list.bytes;
            NSMutableOrderedSet<NSString *> *found = [NSMutableOrderedSet orderedSet];
            for (UInt32 i = 0; i < bytes / sizeof(AudioObjectID); i++) {
                AudioObjectPropertyAddress of = {kAudioProcessPropertyPID, kAudioObjectPropertyScopeGlobal, kAudioObjectPropertyElementMain};
                pid_t pid = 0;
                UInt32 running = 0, length = sizeof pid;
                AudioObjectGetPropertyData(processes[i], &of, 0, NULL, &length, &pid);
                of.mSelector = kAudioProcessPropertyIsRunningOutput;
                length = sizeof running;
                AudioObjectGetPropertyData(processes[i], &of, 0, NULL, &length, &running);
                if (running && pid > 0 && pid != getpid()) [found addObject:[conch_process_app(pid) stringByReplacingOccurrencesOfString:@"\n" withString:@" "]];
            }
            // A list that does not fit is worse than none, because a rule could be missed.
            return [[found.array componentsJoinedByString:@"\n"] getCString:names maxLength:size encoding:NSUTF8StringEncoding];
        }
        return false;
    }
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

// The sound that plays, made of samples or spoken by macOS. One thread uses these.
static AVAudioPlayer *conch_player;
static AVSpeechSynthesizer *conch_synthesizer;
void conch_sound_play(const void *bytes, size_t length) {
    @autoreleasepool {
        conch_player = [[AVAudioPlayer alloc] initWithData:[NSData dataWithBytes:bytes length:length] error:nil];
        [conch_player play];
    }
}
// The best installed voice for a language such as "de". The user can download better ones.
static AVSpeechSynthesisVoice *conch_best_voice(NSString *language) {
    AVSpeechSynthesisVoice *best = [AVSpeechSynthesisVoice voiceWithLanguage:nil];
    if (language.length && ![language isEqualToString:@"auto"] && ![best.language hasPrefix:language]) best = nil;
    NSString *prefix = best ? best.language : language;
    for (AVSpeechSynthesisVoice *voice in AVSpeechSynthesisVoice.speechVoices) {
        if ([voice.language hasPrefix:prefix] && (!best || voice.quality > best.quality)) best = voice;
    }
    return best;
}
void conch_sound_say(const char *text, const char *language) {
    @autoreleasepool {
        if (!conch_synthesizer) conch_synthesizer = [AVSpeechSynthesizer new];
        AVSpeechUtterance *words = [AVSpeechUtterance speechUtteranceWithString:@(text) ?: @""];
        words.voice = conch_best_voice(@(language));
        [conch_synthesizer speakUtterance:words];
    }
}
bool conch_sound_playing(void) {
    @autoreleasepool { return conch_player.isPlaying || conch_synthesizer.isSpeaking; }
}
void conch_sound_stop(void) {
    @autoreleasepool {
        [conch_player stop];
        conch_player = nil;
        [conch_synthesizer stopSpeakingAtBoundary:AVSpeechBoundaryImmediate];
    }
}

// The microphone in open mic, with what the Mac plays taken out of the sound.
static AVAudioEngine *conch_ears;
static id conch_ears_observer;
static NSMutableData *conch_ears_audio;
static _Atomic bool conch_ears_stale;
// Whether the microphone was chosen by name and does not follow the one of macOS.
static bool conch_ears_named;
static AudioDeviceID conch_input_named(NSString *name) {
    AudioObjectPropertyAddress address = {kAudioHardwarePropertyDevices, kAudioObjectPropertyScopeGlobal, kAudioObjectPropertyElementMain};
    UInt32 size = 0;
    if (AudioObjectGetPropertyDataSize(kAudioObjectSystemObject, &address, 0, NULL, &size)) return 0;
    NSMutableData *list = [NSMutableData dataWithLength:size];
    if (AudioObjectGetPropertyData(kAudioObjectSystemObject, &address, 0, NULL, &size, list.mutableBytes)) return 0;
    const AudioDeviceID *devices = list.bytes;
    for (UInt32 i = 0; i < size / sizeof(AudioDeviceID); i++) {
        AudioObjectPropertyAddress inputs = {kAudioDevicePropertyStreams, kAudioDevicePropertyScopeInput, kAudioObjectPropertyElementMain};
        UInt32 streams = 0;
        if (AudioObjectGetPropertyDataSize(devices[i], &inputs, 0, NULL, &streams) || !streams) continue;
        AudioObjectPropertyAddress title = {kAudioObjectPropertyName, kAudioObjectPropertyScopeGlobal, kAudioObjectPropertyElementMain};
        CFStringRef found = NULL;
        UInt32 length = sizeof(found);
        if (AudioObjectGetPropertyData(devices[i], &title, 0, NULL, &length, &found) || !found) continue;
        if ([(__bridge_transfer NSString *)found isEqualToString:name]) return devices[i];
    }
    return 0;
}
void conch_ears_stop(void) {
    @autoreleasepool {
        if (conch_ears_observer) [NSNotificationCenter.defaultCenter removeObserver:conch_ears_observer];
        conch_ears_observer = nil;
        [conch_ears.inputNode removeTapOnBus:0];
        [conch_ears stop];
        conch_ears = nil;
    }
}
// Starts `engine` and returns the rate of its audio, or 0.
static double conch_ears_run(AVAudioEngine *engine, NSMutableData *audio) {
    AVAudioInputNode *input = engine.inputNode;
    AVAudioFormat *format = [input outputFormatForBus:0];
    if (format.sampleRate <= 0 || !format.channelCount) return 0;
    [input removeTapOnBus:0];
    // The replacement needs macOS 27.
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
    [input installTapOnBus:0 bufferSize:1024 format:format block:^(AVAudioPCMBuffer *buffer, AVAudioTime *when) {
        (void)when;
        if (!buffer.floatChannelData) return;
        // With voice processing only the first channel is the cleaned voice.
        const float *samples = buffer.floatChannelData[0];
        NSUInteger stride = buffer.stride;
        @synchronized(audio) {
            // Nobody reads while the app is suspended, and old audio is of no use then.
            if (audio.length > 4 * 1024 * 1024) audio.length = 0;
            for (AVAudioFrameCount i = 0; i < buffer.frameLength; i++) [audio appendBytes:&samples[i * stride] length:sizeof(float)];
        }
    }];
#pragma clang diagnostic pop
    [engine prepare];
    return [engine startAndReturnError:nil] ? format.sampleRate : 0;
}
// Returns the rate of the audio, or 0 when the microphone does not start.
double conch_ears_start(const char *device) {
    @autoreleasepool {
        conch_ears_stop();
        conch_ears_stale = false;
        NSMutableData *audio = [NSMutableData new];
        conch_ears_audio = audio;
        AVAudioEngine *engine = [AVAudioEngine new];
        @try {
            AVAudioInputNode *input = engine.inputNode;
            if (![input setVoiceProcessingEnabled:YES error:nil]) return 0;
            if (@available(macOS 14.0, *)) {
                AVAudioVoiceProcessingOtherAudioDuckingConfiguration ducking = {NO, AVAudioVoiceProcessingOtherAudioDuckingLevelMin};
                input.voiceProcessingOtherAudioDuckingConfiguration = ducking;
            }
            NSString *name = @(device);
            AudioDeviceID chosen = name.length ? conch_input_named(name) : 0;
            conch_ears_named = chosen != 0;
            if (chosen) {
                OSStatus set = AudioUnitSetProperty(input.audioUnit, kAudioOutputUnitProperty_CurrentDevice, kAudioUnitScope_Global, 1, &chosen, sizeof(chosen));
                if (set) return 0;
            }
            conch_ears_observer = [NSNotificationCenter.defaultCenter addObserverForName:AVAudioEngineConfigurationChangeNotification object:engine queue:nil usingBlock:^(NSNotification *note) {
                (void)note;
                conch_ears_stale = true;
            }];
            conch_ears = engine;
            return conch_ears_run(engine, audio);
        } @catch (NSException *exception) {
            return 0;
        }
    }
}
// Goes on after a change of the sound devices and returns the rate, or 0 when the microphone has
// to be opened again. The choice of another microphone than the one of macOS is such a change
// itself: it stops the engine once, right after the start, and a new engine would stop the same way.
double conch_ears_resume(void) {
    @autoreleasepool {
        conch_ears_stale = false;
        if (!conch_ears || !conch_ears_named) return 0;
        @try {
            if (conch_ears.running) return [conch_ears.inputNode outputFormatForBus:0].sampleRate;
            return conch_ears_run(conch_ears, conch_ears_audio);
        } @catch (NSException *exception) {
            return 0;
        }
    }
}
// Whether the sound devices changed. The engine can stop a moment after it said so.
bool conch_ears_changed(void) { return conch_ears_stale || (conch_ears && !conch_ears.running); }
size_t conch_ears_read(float *samples, size_t most) {
    NSMutableData *audio = conch_ears_audio;
    @synchronized(audio) {
        size_t bytes = MIN(audio.length, most * sizeof(float));
        if (!bytes) return 0;
        memcpy(samples, audio.bytes, bytes);
        [audio replaceBytesInRange:NSMakeRange(0, bytes) withBytes:NULL length:0];
        return bytes / sizeof(float);
    }
}

// Drawings, notes, and answers on the screen.
static NSMutableDictionary<NSNumber *, NSPanel *> *conch_sheets;
static char conch_sheet_answer;
static id conch_touch_monitor;
static _Atomic uint64_t conch_touch_count;
// How often the user clicked or scrolled in another app while something was on the screen.
uint64_t conch_touches(void) { return conch_touch_count; }
static const CGFloat conch_card_across = 12, conch_card_down = 8;
static NSAttributedString *conch_card_text(const char *text, bool answer) {
    NSMutableParagraphStyle *lines = [NSMutableParagraphStyle new];
    lines.lineHeightMultiple = 1.1;
    lines.alignment = answer ? NSTextAlignmentCenter : NSTextAlignmentLeft;
    return [[NSAttributedString alloc] initWithString:@(text) ?: @"" attributes:@{
        NSFontAttributeName: [NSFont systemFontOfSize:answer ? 17 : 15],
        NSForegroundColorAttributeName: [NSColor colorWithSRGBRed:0.925 green:0.945 blue:0.929 alpha:1],
        NSParagraphStyleAttributeName: lines,
    }];
}
void conch_sheet_size(const char *text, double widest, bool answer, double *size) {
    @autoreleasepool {
        NSSize room = NSMakeSize(MAX(widest - 2 * conch_card_across, 40), CGFLOAT_MAX);
        NSSize found = [conch_card_text(text, answer) boundingRectWithSize:room options:NSStringDrawingUsesLineFragmentOrigin].size;
        size[0] = ceil(found.width) + 2 * conch_card_across;
        size[1] = ceil(found.height) + 2 * conch_card_down;
    }
}
@interface ConchCard : NSView
@property NSAttributedString *text;
@end
@implementation ConchCard
- (BOOL)isFlipped { return YES; }
- (void)drawRect:(NSRect)dirty {
    (void)dirty;
    [self.text drawWithRect:NSInsetRect(self.bounds, conch_card_across, conch_card_down) options:NSStringDrawingUsesLineFragmentOrigin];
}
@end
static CAShapeLayer *conch_ink(CGPathRef path, CGFloat width, NSColor *color, double start, double length) {
    CAShapeLayer *line = [CAShapeLayer layer];
    line.path = path;
    line.fillColor = nil;
    line.strokeColor = color.CGColor;
    line.lineWidth = width;
    line.lineCap = kCALineCapRound;
    line.lineJoin = kCALineJoinRound;
    if (!NSWorkspace.sharedWorkspace.accessibilityDisplayShouldReduceMotion) {
        CABasicAnimation *draw = [CABasicAnimation animationWithKeyPath:@"strokeEnd"];
        draw.fromValue = @0;
        draw.toValue = @1;
        draw.beginTime = CACurrentMediaTime() + start;
        draw.duration = length;
        draw.fillMode = kCAFillModeBackwards;
        draw.timingFunction = [CAMediaTimingFunction functionWithName:kCAMediaTimingFunctionEaseInEaseOut];
        [line addAnimation:draw forKey:@"draw"];
    }
    return line;
}
void conch_sheet_remove(uint64_t number) {
    NSPanel *panel = conch_sheets[@(number)];
    if (!panel) return;
    [conch_sheets removeObjectForKey:@(number)];
    conch_fade(panel, false);
    if (conch_sheets.count) return;
    if (conch_touch_monitor) [NSEvent removeMonitor:conch_touch_monitor];
    conch_touch_monitor = nil;
}
// Draws `lines` lines, whose points follow each other in `points`, and a card with `text` unless
// its frame is empty. Places count from the top left of the main display.
void conch_sheet_draw(uint64_t number, const double *points, const int *counts, int lines, const double *card, const char *text, bool answer) {
    if (!conch_sheets) conch_sheets = [NSMutableDictionary new];
    if (!conch_touch_monitor) {
        conch_touch_monitor = [NSEvent addGlobalMonitorForEventsMatchingMask:NSEventMaskScrollWheel | NSEventMaskLeftMouseDown | NSEventMaskRightMouseDown handler:^(NSEvent *event) {
            (void)event;
            conch_touch_count++;
        }];
    }
    double top = NSMaxY(NSScreen.screens.firstObject.frame);
    NSRect words = NSMakeRect(card[0], top - card[1] - card[3], card[2], card[3]);
    NSRect frame = NSWidth(words) > 0 ? NSInsetRect(words, -24, -24) : NSZeroRect;
    int total = 0;
    for (int i = 0; i < lines; i++) total += counts[i];
    for (int i = 0; i < total; i++) {
        NSRect spot = NSInsetRect(NSMakeRect(points[2 * i], top - points[2 * i + 1], 0, 0), -8, -8);
        frame = NSIsEmptyRect(frame) ? spot : NSUnionRect(frame, spot);
    }
    frame = NSIntegralRect(frame);
    NSPanel *panel = [[NSPanel alloc] initWithContentRect:frame styleMask:NSWindowStyleMaskBorderless | NSWindowStyleMaskNonactivatingPanel backing:NSBackingStoreBuffered defer:NO];
    panel.releasedWhenClosed = NO;
    panel.opaque = NO;
    panel.backgroundColor = NSColor.clearColor;
    panel.hasShadow = NO;
    panel.ignoresMouseEvents = YES;
    panel.hidesOnDeactivate = NO;
    panel.animationBehavior = NSWindowAnimationBehaviorNone;
    panel.level = NSFloatingWindowLevel;
    panel.collectionBehavior = NSWindowCollectionBehaviorFullScreenAuxiliary | NSWindowCollectionBehaviorTransient | NSWindowCollectionBehaviorIgnoresCycle;
    NSView *content = panel.contentView;
    content.wantsLayer = YES;
    NSColor *coral = [NSColor colorWithSRGBRed:0.93 green:0.36 blue:0.24 alpha:1];
    double start = 0.05;
    for (int i = 0; i < lines; i++) {
        CGMutablePathRef path = CGPathCreateMutable();
        double length = 0;
        for (int k = 0; k < counts[i]; k++, points += 2) {
            double x = points[0] - NSMinX(frame), y = top - points[1] - NSMinY(frame);
            if (k) {
                CGPathAddLineToPoint(path, NULL, x, y);
                length += hypot(points[0] - points[-2], points[1] - points[-1]);
            } else {
                CGPathMoveToPoint(path, NULL, x, y);
            }
        }
        double lasts = MIN(0.6, MAX(0.12, length / 1400));
        [content.layer addSublayer:conch_ink(path, 7, [NSColor colorWithSRGBRed:0 green:0 blue:0 alpha:0.28], start, lasts)];
        [content.layer addSublayer:conch_ink(path, 4, coral, start, lasts)];
        CGPathRelease(path);
        start += lasts;
    }
    if (NSWidth(words) > 0) {
        NSRect place = NSOffsetRect(words, -NSMinX(frame), -NSMinY(frame));
        CALayer *back = [CALayer layer];
        back.frame = place;
        back.backgroundColor = [NSColor colorWithSRGBRed:0.11 green:0.133 blue:0.125 alpha:answer ? 0.92 : 1].CGColor;
        back.borderColor = [NSColor colorWithSRGBRed:0.925 green:0.945 blue:0.929 alpha:0.13].CGColor;
        back.borderWidth = 1;
        back.cornerRadius = 10;
        back.shadowOpacity = 0.35;
        back.shadowRadius = 8;
        back.shadowOffset = CGSizeMake(0, -4);
        [content.layer addSublayer:back];
        ConchCard *note = [[ConchCard alloc] initWithFrame:place];
        note.text = conch_card_text(text, answer);
        [content addSubview:note];
    }
    if (answer) objc_setAssociatedObject(panel, &conch_sheet_answer, @YES, OBJC_ASSOCIATION_RETAIN);
    conch_sheets[@(number)] = panel;
    conch_fade(panel, true);
}
// Where the widget is, from the top left of the main display. Returns false while it is hidden.
bool conch_widget_frame(void *window, double *values) {
    NSWindow *panel = (__bridge NSWindow *)window;
    if (!conch_widget_shown(window)) return false;
    NSRect frame = panel.frame;
    double found[] = {NSMinX(frame), NSMaxY(NSScreen.screens.firstObject.frame) - NSMaxY(frame), NSWidth(frame), NSHeight(frame)};
    memcpy(values, found, sizeof(found));
    return true;
}
// The part of each screen that windows can use, from the top left of the main display.
int conch_screens(double *values, int most) {
    @autoreleasepool {
        double top = NSMaxY(NSScreen.screens.firstObject.frame);
        int count = 0;
        for (NSScreen *screen in NSScreen.screens) {
            if (count == most) break;
            NSRect area = screen.visibleFrame;
            double found[] = {NSMinX(area), top - NSMaxY(area), NSWidth(area), NSHeight(area)};
            memcpy(values + 4 * count++, found, sizeof(found));
        }
        return count;
    }
}
// Where the pointer is, from the top left of the main display, and how many seconds ago a button
// or the wheel of the mouse was used. What Cua Driver sends to a window is neither.
void conch_mouse(double *values) {
    NSPoint at = NSEvent.mouseLocation;
    const CGEventType types[] = {kCGEventLeftMouseDown, kCGEventRightMouseDown, kCGEventScrollWheel};
    double used = DBL_MAX;
    for (int i = 0; i < 3; i++) used = MIN(used, CGEventSourceSecondsSinceLastEventType(kCGEventSourceStateHIDSystemState, types[i]));
    values[0] = at.x;
    values[1] = NSMaxY(NSScreen.screens.firstObject.frame) - at.y;
    values[2] = used;
}
// The number of the front window at a place, or 0.
// Cua Driver draws its pointer in a window that covers the whole screen and lets clicks through.
static bool conch_is_driver(NSDictionary *window) {
    if ([window[(id)kCGWindowOwnerName] isEqual:@"Cua Driver"]) return true;
    pid_t pid = [window[(id)kCGWindowOwnerPID] intValue];
    return [[NSRunningApplication runningApplicationWithProcessIdentifier:pid].bundleIdentifier isEqual:@"com.trycua.driver"];
}
int64_t conch_window_at(double x, double y) {
    @autoreleasepool {
        NSArray *windows = CFBridgingRelease(CGWindowListCopyWindowInfo(kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements, kCGNullWindowID));
        for (NSDictionary *window in windows) {
            CGRect bounds;
            // What Conch shows over windows lies in a higher layer. Its main window covers like any other.
            if ([window[(id)kCGWindowLayer] intValue] != 0) continue;
            if ([window[(id)kCGWindowAlpha] doubleValue] <= 0) continue;
            if (!CGRectMakeWithDictionaryRepresentation((CFDictionaryRef)window[(id)kCGWindowBounds], &bounds)) continue;
            if (CGRectContainsPoint(bounds, CGPointMake(x, y)) && !conch_is_driver(window)) return [window[(id)kCGWindowNumber] longLongValue];
        }
        return 0;
    }
}
// The process of the window at a place, with those of Conch that take clicks, or 0.
int conch_process_at(double x, double y) {
    @autoreleasepool {
        NSArray *windows = CFBridgingRelease(CGWindowListCopyWindowInfo(kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements, kCGNullWindowID));
        for (NSDictionary *window in windows) {
            CGRect bounds;
            pid_t pid = [window[(id)kCGWindowOwnerPID] intValue];
            int layer = [window[(id)kCGWindowLayer] intValue];
            // The drawings of Conch have no name, and clicks go through them.
            if (pid == getpid() ? ![window[(id)kCGWindowName] length] : layer != 0) continue;
            if ([window[(id)kCGWindowAlpha] doubleValue] <= 0) continue;
            if (!CGRectMakeWithDictionaryRepresentation((CFDictionaryRef)window[(id)kCGWindowBounds], &bounds)) continue;
            if (CGRectContainsPoint(bounds, CGPointMake(x, y)) && !conch_is_driver(window)) return pid;
        }
        return 0;
    }
}
bool conch_window_bounds(int64_t number, double *values) {
    @autoreleasepool {
        NSArray *windows = CFBridgingRelease(CGWindowListCopyWindowInfo(kCGWindowListOptionIncludingWindow, (CGWindowID)number));
        NSDictionary *window = windows.firstObject;
        CGRect bounds;
        if (![window[(id)kCGWindowIsOnscreen] boolValue]) return false;
        if (!CGRectMakeWithDictionaryRepresentation((CFDictionaryRef)window[(id)kCGWindowBounds], &bounds)) return false;
        double found[] = {bounds.origin.x, bounds.origin.y, bounds.size.width, bounds.size.height};
        memcpy(values, found, sizeof(found));
        return true;
    }
}

// The sound of the output that macOS uses.
static AudioObjectPropertyAddress conch_output(AudioObjectPropertySelector what) {
    return (AudioObjectPropertyAddress){what, kAudioObjectPropertyScopeOutput, kAudioObjectPropertyElementMain};
}
static AudioDeviceID conch_output_device(void) {
    AudioObjectPropertyAddress address = {kAudioHardwarePropertyDefaultOutputDevice, kAudioObjectPropertyScopeGlobal, kAudioObjectPropertyElementMain};
    AudioDeviceID device = 0;
    UInt32 size = sizeof(device);
    return AudioObjectGetPropertyData(kAudioObjectSystemObject, &address, 0, NULL, &size, &device) ? 0 : device;
}
static bool conch_settable(AudioDeviceID device, AudioObjectPropertyAddress address) {
    Boolean can = false;
    return AudioObjectHasProperty(device, &address) && !AudioObjectIsPropertySettable(device, &address, &can) && can;
}
// Leaves alone what the output cannot change. Returns false without an output.
bool conch_sound(double *level, int *muted) {
    AudioDeviceID device = conch_output_device();
    if (!device) return false;
    AudioObjectPropertyAddress volume = conch_output(kAudioHardwareServiceDeviceProperty_VirtualMainVolume);
    Float32 now = 0;
    UInt32 size = sizeof(now);
    if (conch_settable(device, volume) && !AudioObjectGetPropertyData(device, &volume, 0, NULL, &size, &now)) *level = now;
    AudioObjectPropertyAddress mute = conch_output(kAudioDevicePropertyMute);
    UInt32 on = 0;
    size = sizeof(on);
    if (conch_settable(device, mute) && !AudioObjectGetPropertyData(device, &mute, 0, NULL, &size, &on)) *muted = on != 0;
    return true;
}
// A number below 0 changes nothing.
bool conch_set_sound(double level, int muted) {
    AudioDeviceID device = conch_output_device();
    if (!device) return false;
    bool done = true;
    if (level >= 0) {
        AudioObjectPropertyAddress volume = conch_output(kAudioHardwareServiceDeviceProperty_VirtualMainVolume);
        Float32 to = level;
        done = !AudioObjectSetPropertyData(device, &volume, 0, NULL, sizeof(to), &to);
    }
    if (done && muted >= 0) {
        AudioObjectPropertyAddress mute = conch_output(kAudioDevicePropertyMute);
        UInt32 on = muted;
        done = !AudioObjectSetPropertyData(device, &mute, 0, NULL, sizeof(on), &on);
    }
    return done;
}

// The camera. It is on only from `conch_camera_open` to `conch_camera_close`.
@interface ConchCamera : NSObject <AVCaptureVideoDataOutputSampleBufferDelegate>
@property(nonatomic, strong) AVCaptureSession *session;
@property(atomic, strong) CIImage *latest;
@property(atomic) double began;
@end
@implementation ConchCamera
- (void)captureOutput:(AVCaptureOutput *)output didOutputSampleBuffer:(CMSampleBufferRef)sample fromConnection:(AVCaptureConnection *)connection {
    (void)output;
    (void)connection;
    CVImageBufferRef frame = CMSampleBufferGetImageBuffer(sample);
    if (!frame) return;
    self.latest = [CIImage imageWithCVImageBuffer:frame];
    if (!self.began) self.began = CACurrentMediaTime();
}
@end
int conch_camera_status(void) {
    return (int)[AVCaptureDevice authorizationStatusForMediaType:AVMediaTypeVideo];
}
// Asks for the permission once. macOS shows its question, and the answer comes later.
void conch_camera_ask(void) {
    if (conch_camera_status() != AVAuthorizationStatusNotDetermined) return;
    [AVCaptureDevice requestAccessForMediaType:AVMediaTypeVideo completionHandler:^(BOOL granted) { (void)granted; }];
}
// The cameras that work now, first the one of macOS. The one in a closed lid does not.
static NSArray<AVCaptureDevice *> *conch_cameras(void) {
    NSMutableArray *types = [NSMutableArray arrayWithObject:AVCaptureDeviceTypeBuiltInWideAngleCamera];
    AVCaptureDevice *first = nil;
    if (@available(macOS 14.0, *)) {
        [types addObject:AVCaptureDeviceTypeExternal];
    } else {
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
        [types addObject:AVCaptureDeviceTypeExternalUnknown];
#pragma clang diagnostic pop
    }
    if (@available(macOS 13.0, *)) first = AVCaptureDevice.systemPreferredCamera;
    if (!first) first = [AVCaptureDevice defaultDeviceWithMediaType:AVMediaTypeVideo];
    NSArray *all = [AVCaptureDeviceDiscoverySession discoverySessionWithDeviceTypes:types mediaType:AVMediaTypeVideo position:AVCaptureDevicePositionUnspecified].devices;
    NSMutableOrderedSet *found = [NSMutableOrderedSet new];
    if (first) [found addObject:first];
    [found addObjectsFromArray:all];
    return [found.array filteredArrayUsingPredicate:[NSPredicate predicateWithBlock:^BOOL(AVCaptureDevice *camera, NSDictionary *bindings) {
        (void)bindings;
        return camera.isConnected && !camera.isSuspended;
    }]];
}
// Their names, one on each line.
void conch_camera_names(char *names, size_t size) {
    @autoreleasepool {
        NSArray *all = [conch_cameras() valueForKey:@"localizedName"];
        strlcpy(names, [all componentsJoinedByString:@"\n"].UTF8String ?: "", size);
    }
}
// Turns on the camera of that name. Returns NULL when it cannot.
void *conch_camera_open(const char *name) {
    @autoreleasepool {
        AVCaptureDevice *device = nil;
        for (AVCaptureDevice *camera in conch_cameras()) {
            if (device) break;
            if ([camera.localizedName isEqualToString:@(name)]) device = camera;
        }
        AVCaptureDeviceInput *input = device ? [AVCaptureDeviceInput deviceInputWithDevice:device error:nil] : nil;
        ConchCamera *camera = [ConchCamera new];
        AVCaptureVideoDataOutput *output = [AVCaptureVideoDataOutput new];
        AVCaptureSession *session = [AVCaptureSession new];
        if (!input || ![session canAddInput:input] || ![session canAddOutput:output]) return NULL;
        [session addInput:input];
        [session addOutput:output];
        if ([session canSetSessionPreset:AVCaptureSessionPreset1280x720]) session.sessionPreset = AVCaptureSessionPreset1280x720;
        [output setSampleBufferDelegate:camera queue:dispatch_queue_create("conch.camera", DISPATCH_QUEUE_SERIAL)];
        camera.session = session;
        [session startRunning];
        return (__bridge_retained void *)camera;
    }
}
// A picture as a JPEG in base64, for `free`, once the camera had `settle` seconds to adapt to the
// light. NULL until then.
char *conch_camera_picture(void *open, double settle) {
    @autoreleasepool {
        ConchCamera *camera = (__bridge ConchCamera *)open;
        CIImage *image = camera.latest;
        if (!image || CACurrentMediaTime() - camera.began < settle) return NULL;
        double scale = MIN(1, 1280 / MAX(image.extent.size.width, image.extent.size.height));
        image = [image imageByApplyingTransform:CGAffineTransformMakeScale(scale, scale)];
        CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
        NSData *picture = [[CIContext context] JPEGRepresentationOfImage:image colorSpace:space options:@{}];
        CGColorSpaceRelease(space);
        NSString *text = [picture base64EncodedStringWithOptions:0];
        return text.length ? strdup(text.UTF8String) : NULL;
    }
}
void conch_camera_close(void *open) {
    @autoreleasepool {
        ConchCamera *camera = (__bridge_transfer ConchCamera *)open;
        [camera.session stopRunning];
    }
}

// Screenshots.
// Whether the veil covers a window: all but the icon in the menu bar and, with its marks, the
// drawings.
static bool conch_veils(NSWindow *window) {
    if (!conch_veil_on || window.level == NSStatusWindowLevel) return false;
    bool drawing = [conch_sheets.allValues containsObject:(NSPanel *)window] && !objc_getAssociatedObject(window, &conch_sheet_answer);
    return !(conch_veil_marks && drawing);
}
// Sets what a window shows at once, also when it is fading.
static void conch_alpha(NSWindow *window, double alpha) {
    [NSAnimationContext runAnimationGroup:^(NSAnimationContext *context) {
        context.duration = 0;
        window.animator.alphaValue = alpha;
    }];
    window.alphaValue = alpha;
}
// Hides the windows of Conch or brings them back. With `marks`, drawings stay.
void conch_veil(bool on, bool marks) {
    if (on) {
        conch_veil_marks = marks;
        conch_veil_on = true;
    }
    for (NSWindow *window in NSApp.windows) {
        if (!conch_veils(window)) continue;
        NSNumber *shows = objc_getAssociatedObject(window, &conch_veiled);
        if (on) {
            if (shows || !window.isVisible) continue;
            // One that is still fading in has to come back whole.
            bool leaves = objc_getAssociatedObject(window, &conch_fade_out) != nil;
            objc_setAssociatedObject(window, &conch_veiled, @(!leaves), OBJC_ASSOCIATION_RETAIN);
            conch_alpha(window, 0);
            continue;
        }
        if (!shows) continue;
        objc_setAssociatedObject(window, &conch_veiled, nil, OBJC_ASSOCIATION_RETAIN);
        if (shows.boolValue) {
            conch_alpha(window, 1);
        } else {
            [window orderOut:nil];
        }
    }
    if (!on) conch_veil_on = false;
}
// Whether no window of Conch shows that the veil hides. One can have come after the veil.
bool conch_veil_holds(void) {
    for (NSWindow *window in NSApp.windows) {
        if (conch_veils(window) && window.isVisible && window.alphaValue > 0) return false;
    }
    return true;
}
// The names of the apps that show anything on the main screen, one on each line.
void conch_seen(char *names, size_t size) {
    @autoreleasepool {
        names[0] = 0;
        CGRect main = CGDisplayBounds(CGMainDisplayID());
        NSMutableOrderedSet<NSString *> *found = [NSMutableOrderedSet new];
        NSArray *windows = CFBridgingRelease(CGWindowListCopyWindowInfo(kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements, kCGNullWindowID));
        for (NSDictionary *window in windows) {
            CGRect bounds;
            if ([window[(id)kCGWindowOwnerPID] intValue] == getpid()) continue;
            if ([window[(id)kCGWindowAlpha] doubleValue] <= 0) continue;
            if (!CGRectMakeWithDictionaryRepresentation((CFDictionaryRef)window[(id)kCGWindowBounds], &bounds)) continue;
            // An icon in the menu bar shows nothing of its app. What opens from it can be in the
            // same layer and hangs below the bar.
            bool status = [window[(id)kCGWindowLayer] intValue] == CGWindowLevelForKey(kCGStatusWindowLevelKey);
            if (status && bounds.size.height <= 44 && CGRectGetMinY(bounds) <= CGRectGetMinY(main) + 2) continue;
            if (!CGRectIntersectsRect(bounds, main)) continue;
            pid_t pid = [window[(id)kCGWindowOwnerPID] intValue];
            NSString *name = window[(id)kCGWindowOwnerName];
            NSString *shown = [NSRunningApplication runningApplicationWithProcessIdentifier:pid].localizedName;
            if (name) [found addObject:name];
            if (shown) [found addObject:shown];
        }
        strlcpy(names, [found.array componentsJoinedByString:@"\n"].UTF8String ?: "", size);
    }
}
// Draws sheets into the picture of a window, whose place counts from the top left of the main
// display. What lies beyond the window makes the picture larger.
bool conch_shot_add(const char *file, const double *bounds, const uint64_t *sheets, int count) {
    @autoreleasepool {
        NSURL *url = [NSURL fileURLWithPath:@(file)];
        CGImageSourceRef source = CGImageSourceCreateWithURL((__bridge CFURLRef)url, NULL);
        CGImageRef picture = source ? CGImageSourceCreateImageAtIndex(source, 0, NULL) : NULL;
        if (source) CFRelease(source);
        if (!picture) return false;
        double top = NSMaxY(NSScreen.screens.firstObject.frame);
        NSRect window = NSMakeRect(bounds[0], top - bounds[1] - bounds[3], bounds[2], bounds[3]);
        NSRect whole = window;
        double scale = CGImageGetWidth(picture) / NSWidth(window);
        for (int i = 0; i < count; i++) {
            NSPanel *panel = conch_sheets[@(sheets[i])];
            if (panel) whole = NSUnionRect(whole, panel.frame);
        }
        CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
        CGContextRef context = CGBitmapContextCreate(NULL, ceil(NSWidth(whole) * scale), ceil(NSHeight(whole) * scale), 8, 0, space, (CGBitmapInfo)kCGImageAlphaPremultipliedLast);
        CGColorSpaceRelease(space);
        if (!context) {
            CGImageRelease(picture);
            return false;
        }
        CGContextScaleCTM(context, scale, scale);
        CGContextTranslateCTM(context, -NSMinX(whole), -NSMinY(whole));
        CGContextDrawImage(context, window, picture);
        CGImageRelease(picture);
        for (int i = 0; i < count; i++) {
            NSPanel *panel = conch_sheets[@(sheets[i])];
            if (!panel) continue;
            CGContextSaveGState(context);
            CGContextTranslateCTM(context, NSMinX(panel.frame), NSMinY(panel.frame));
            [panel.contentView.layer renderInContext:context];
            CGContextRestoreGState(context);
        }
        CGImageRef result = CGBitmapContextCreateImage(context);
        CGContextRelease(context);
        if (!result) return false;
        CGImageDestinationRef target = CGImageDestinationCreateWithURL((__bridge CFURLRef)url, CFSTR("public.png"), 1, NULL);
        if (target) CGImageDestinationAddImage(target, result, NULL);
        bool done = target && CGImageDestinationFinalize(target);
        if (target) CFRelease(target);
        CGImageRelease(result);
        return done;
    }
}
bool conch_shot_copy(const char *file) {
    @autoreleasepool {
        NSData *picture = [NSData dataWithContentsOfFile:@(file)];
        if (!picture.length) return false;
        NSPasteboard *board = NSPasteboard.generalPasteboard;
        [board clearContents];
        return [board setData:picture forType:NSPasteboardTypePNG];
    }
}
// The folder that the user chose for the screenshots of macOS. Returns false without a choice.
bool conch_shot_folder(char *path, size_t size) {
    @autoreleasepool {
        path[0] = 0;
        NSString *chosen = CFBridgingRelease(CFPreferencesCopyAppValue(CFSTR("location"), CFSTR("com.apple.screencapture")));
        if (![chosen isKindOfClass:NSString.class] || !chosen.length) return false;
        strlcpy(path, chosen.stringByExpandingTildeInPath.fileSystemRepresentation, size);
        return true;
    }
}

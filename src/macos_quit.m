#import <AppKit/AppKit.h>
#import <objc/runtime.h>
#include <stdbool.h>

extern void jacaplan_request_quit(void);

static NSApplicationTerminateReply requestQuit(
    __unused id self, __unused SEL command, __unused NSApplication *app
) {
    jacaplan_request_quit();
    // JacaPlan exits through its event loop once any save decisions are resolved.
    return NSTerminateCancel;
}

static bool addDelegateMethod(SEL selector, IMP implementation) {
    id delegate = [NSApp.delegate retain];
    struct objc_method_description method =
        protocol_getMethodDescription(@protocol(NSApplicationDelegate), selector, NO, YES);

    // Keep winit's delegate and its event-loop callbacks in place.
    bool installed = delegate && method.types && class_addMethod(
        object_getClass(delegate), selector, implementation, method.types
    );
    if (installed) {
        // Refresh AppKit's cached delegate capabilities.
        NSApp.delegate = nil;
        NSApp.delegate = delegate;
    }
    [delegate release];
    return installed;
}

bool jacaplan_install_quit_handler(void) {
    return addDelegateMethod(@selector(applicationShouldTerminate:), (IMP)requestQuit);
}

// Finder may send an open event before eframe creates the first window.
static bool awaitingDocument;
static NSString *launchDocument;

static BOOL openFile(__unused id self, __unused SEL command, __unused NSApplication *app,
                     NSString *path) {
    if (!path.isAbsolutePath) return NO;
    if (awaitingDocument) {
        awaitingDocument = false;
        launchDocument = [path copy];
        return YES;
    }
    // A subsequent double-click must leave the current plan and unsaved edits intact.
    NSTask *task = [[[NSTask alloc] init] autorelease];
    task.executableURL = NSBundle.mainBundle.executableURL;
    task.arguments = @[path];
    return [task launchAndReturnError:NULL];
}

void jacaplan_prepare_documents(bool emptyWindow) {
    @autoreleasepool {
        if (![NSBundle.mainBundle objectForInfoDictionaryKey:@"CFBundleDocumentTypes"]) return;
        awaitingDocument = emptyWindow;
        [NSNotificationCenter.defaultCenter
            addObserverForName:NSApplicationWillFinishLaunchingNotification object:nil queue:nil
            usingBlock:^(__unused NSNotification *notification) {
                addDelegateMethod(@selector(application:openFile:), (IMP)openFile);
            }];
    }
}

const char *jacaplan_launch_document(void) {
    awaitingDocument = false;
    NSString *path = [launchDocument autorelease];
    launchDocument = nil;
    return path.fileSystemRepresentation;
}

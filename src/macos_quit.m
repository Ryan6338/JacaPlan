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

bool jacaplan_install_quit_handler(void) {
    id delegate = [NSApp.delegate retain];
    SEL selector = @selector(applicationShouldTerminate:);
    struct objc_method_description method =
        protocol_getMethodDescription(@protocol(NSApplicationDelegate), selector, NO, YES);

    // Keep winit's delegate and its event-loop callbacks in place.
    bool installed = delegate && method.types && class_addMethod(
        object_getClass(delegate), selector, (IMP)requestQuit, method.types
    );
    if (installed) {
        // Refresh AppKit's cached delegate capabilities.
        NSApp.delegate = nil;
        NSApp.delegate = delegate;
    }
    [delegate release];
    return installed;
}

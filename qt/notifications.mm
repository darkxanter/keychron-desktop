#import <Foundation/Foundation.h>
#import <UserNotifications/UserNotifications.h>
#include "notifications.h"

// Deliver an alert even when the settings window is in the foreground.
@interface KeychronAlerts : NSObject <UNUserNotificationCenterDelegate>
@end

@implementation KeychronAlerts
- (void)userNotificationCenter:(UNUserNotificationCenter *)center
       willPresentNotification:(UNNotification *)notification
         withCompletionHandler:(void (^)(UNNotificationPresentationOptions))completion {
    if (@available(macOS 11.0, *)) {
        completion(UNNotificationPresentationOptionBanner | UNNotificationPresentationOptionList);
    } else {
        completion(UNNotificationPresentationOptionAlert);
    }
}
@end

void notifyMac(const QString &name, const QString &title, const QString &body) {
    @autoreleasepool {
        if (![NSBundle mainBundle].bundleIdentifier) {
            NSLog(@"Launch Keychron Desktop.app to enable notifications.");
            return;
        }
        static KeychronAlerts *delegate = [KeychronAlerts new];
        UNUserNotificationCenter *center = [UNUserNotificationCenter currentNotificationCenter];
        center.delegate = delegate;
        UNMutableNotificationContent *content = [UNMutableNotificationContent new];
        content.title = title.toNSString();
        content.body = body.toNSString();
        UNNotificationRequest *request =
            [UNNotificationRequest requestWithIdentifier:name.toNSString()
                                                 content:content
                                                 trigger:nil];
#if !__has_feature(objc_arc)
        [content release];
#endif
        [center requestAuthorizationWithOptions:UNAuthorizationOptionAlert
                              completionHandler:^(BOOL granted, NSError *error) {
                                if (error)
                                    NSLog(@"Notification permission error: %@", error);
                                if (granted) {
                                    [center
                                        addNotificationRequest:request
                                         withCompletionHandler:^(NSError *failure) {
                                           if (failure)
                                               NSLog(@"Notification delivery error: %@", failure);
                                         }];
                                }
                              }];
    }
}

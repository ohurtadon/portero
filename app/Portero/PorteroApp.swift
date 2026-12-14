import AppKit
import Darwin
import SwiftUI
import UserNotifications

@main
enum PorteroMain {
    @MainActor static func main() {
        if let status = runServiceLogWorker() { exit(status) }
        PorteroApp.main()
    }
}

struct PorteroApp: App {
    @State private var model = MenuModel()
    @NSApplicationDelegateAdaptor(NotificationDelegate.self) private var notificationDelegate

    var body: some Scene {
        MenuBarExtra {
            MenuPopover(model: model)
                .background(PopoverVisibility { model.setPopoverOpen($0) })
        } label: {
            HStack(spacing: 4) {
                Image("PorteroMenuIcon")
                    .renderingMode(.template)
                    .resizable()
                    .scaledToFit()
                    .frame(width: 18, height: 18)
                if let snapshot = model.state.snapshot {
                    Text(verbatim: snapshot.developmentCount.formatted())
                        .monospacedDigit()
                }
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(Text("menu.title"))
            .accessibilityValue(Text(verbatim: model.state.snapshot?.developmentCount.formatted() ?? ""))
        }
        .menuBarExtraStyle(.window)

        Settings {
            PreferencesView(model: model)
        }
    }
}

final class NotificationDelegate: NSObject, NSApplicationDelegate, UNUserNotificationCenterDelegate {
    func applicationWillFinishLaunching(_ notification: Notification) {
        UNUserNotificationCenter.current().delegate = self
    }

    nonisolated func userNotificationCenter(
        _ center: UNUserNotificationCenter,
        willPresent notification: UNNotification
    ) async -> UNNotificationPresentationOptions {
        [.banner, .list]
    }
}

import AppKit
import Darwin
import SwiftUI
import UserNotifications

@main
enum PortinelMain {
    @MainActor static func main() {
        if let status = runServiceLogWorker() { exit(status) }
        PortinelApp.main()
    }
}

struct PortinelApp: App {
    @State private var model = MenuModel()
    @NSApplicationDelegateAdaptor(NotificationDelegate.self) private var notificationDelegate

    var body: some Scene {
        MenuBarExtra {
            MenuPopover(model: model)
                .background(PopoverVisibility { model.setSurfaceVisible(.popover, $0) })
        } label: {
            HStack(spacing: 4) {
                Image("PortinelMenuIcon")
                    .renderingMode(.template)
                    .resizable()
                    .scaledToFit()
                    .frame(width: 18, height: 18)
                if let snapshot = model.state.snapshot {
                    Text(verbatim: snapshot.developmentCount.formatted())
                        .monospacedDigit()
                }
            }
            .onAppear { MainWindow.shared.model = model }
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

/// A regular window with the same content as the popover. macOS hides menu bar items that do not
/// fit (a crowded menu bar, or a notch), and Portinel has no Dock icon, so opening the app again
/// must always reach the list even when its menu bar icon is hidden.
@MainActor
final class MainWindow {
    static let shared = MainWindow()

    var model: MenuModel?
    private var window: NSWindow?

    func show() {
        guard let model else { return }
        if window == nil {
            let content = MenuPopover(model: model)
                .environment(\.menuSurface, .window)
                .background(PopoverVisibility { [weak model] in model?.setSurfaceVisible(.window, $0) })
            let window = NSWindow(contentViewController: NSHostingController(rootView: content))
            window.title = String(localized: "menu.title")
            window.styleMask = [.titled, .closable, .miniaturizable]
            window.isReleasedWhenClosed = false
            window.center()
            self.window = window
        }
        NSApplication.shared.activate()
        window?.makeKeyAndOrderFront(nil)
    }
}

final class NotificationDelegate: NSObject, NSApplicationDelegate, UNUserNotificationCenterDelegate {
    func applicationWillFinishLaunching(_ notification: Notification) {
        UNUserNotificationCenter.current().delegate = self
    }

    @MainActor
    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        MainWindow.shared.show()
        return true
    }

    nonisolated func userNotificationCenter(
        _ center: UNUserNotificationCenter,
        willPresent notification: UNNotification
    ) async -> UNNotificationPresentationOptions {
        [.banner, .list]
    }
}

import AppKit
import SwiftUI

/// MenuBarExtra can keep its content mounted after the window is dismissed. The view also lets
/// its window show tooltips while the app is inactive.
struct PopoverVisibility: NSViewRepresentable {
    let changed: @MainActor (Bool) -> Void

    func makeNSView(context: Context) -> VisibilityView {
        VisibilityView(changed: changed)
    }

    func updateNSView(_ view: VisibilityView, context: Context) {
        view.changed = changed
    }

    static func dismantleNSView(_ view: VisibilityView, coordinator: ()) {
        view.detach()
    }
}

@MainActor
final class VisibilityView: NSView {
    var changed: @MainActor (Bool) -> Void

    init(changed: @escaping @MainActor (Bool) -> Void) {
        self.changed = changed
        super.init(frame: .zero)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("VisibilityView requires a visibility callback")
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        let notifications = NotificationCenter.default
        notifications.removeObserver(self)
        if let window {
            // The menu bar window rarely makes the app active, and AppKit hides the tooltips of an
            // inactive app's windows unless the window allows them.
            window.allowsToolTipsWhenApplicationIsInactive = true
            for name in [NSWindow.didChangeOcclusionStateNotification, NSWindow.willCloseNotification] {
                notifications.addObserver(self, selector: #selector(windowChanged(_:)), name: name, object: window)
            }
        }
        reportVisibility()
    }

    func detach() {
        NotificationCenter.default.removeObserver(self)
        changed(false)
    }

    @objc private func windowChanged(_ notification: Notification) {
        if notification.name == NSWindow.willCloseNotification {
            changed(false)
        } else {
            reportVisibility()
        }
    }

    private func reportVisibility() {
        changed(window?.isVisible == true && window?.occlusionState.contains(.visible) == true)
    }
}

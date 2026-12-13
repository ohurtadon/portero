import Foundation
import Observation

@MainActor
@Observable
final class MenuModel {
    private(set) var state = MenuState(snapshot: nil, scanFailed: false)
    @ObservationIgnored private var session: PorteroSession?

    init() {
        let observer = SnapshotObserver { [weak self] state in
            DispatchQueue.main.async { [weak self] in
                self?.state = state
            }
        }
        do {
            session = try startDaemon(observer: observer)
        } catch {
            state = MenuState(snapshot: nil, scanFailed: true)
        }
    }

    func setPopoverOpen(_ open: Bool) {
        session?.setPopoverOpen(open: open)
    }
}

private final class SnapshotObserver: PorteroObserver {
    private let publish: @Sendable (MenuState) -> Void

    init(publish: @escaping @Sendable (MenuState) -> Void) {
        self.publish = publish
    }

    func stateChanged(state: MenuState) {
        publish(state)
    }

    // The read-only popover renders complete states. Event-driven actions arrive in later blocks.
    func eventsReceived(events: [ListenerEvent]) {}
}

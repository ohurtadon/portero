import AppKit
import Darwin
import Observation
import SwiftUI
import UserNotifications

@MainActor
@Observable
final class MenuModel {
    private(set) var state = MenuState(snapshot: nil, scanFailed: false) {
        didSet { syncFavorites() }
    }
    private(set) var preferences: MenuPreferences
    private var notificationsEnabled: Bool
    private(set) var notificationPermissionFailed = false
    private(set) var requestingNotificationPermission = false
    private(set) var actionMessage: String?
    private(set) var manifestReview: ManifestReview?
    private(set) var approvingManifest = false
    private(set) var visibleSurfaces: Set<Surface> = []
    /// Favorite ports, each tied to a project and a port. Local app state only.
    private(set) var favorites: [FavoritePort] = []
    /// Favorites with no listener right now. They stay visible, marked as closed.
    private(set) var closedFavorites: [FavoritePort] = []
    var favoritesOnly: Bool {
        didSet { defaults.set(favoritesOnly, forKey: Key.favoritesOnly) }
    }
    /// Which view the list shows: what is listening, or the services of the projects' manifests.
    var section: Section {
        didSet { defaults.set(section.rawValue, forKey: Key.section) }
    }

    enum Section: String { case ports, services }

    enum Surface { case popover, window }
    private(set) var actingServices: Set<[String]> = []
    private(set) var stopping: Set<UInt32> = []
    @ObservationIgnored private var session: PortinelSession?
    @ObservationIgnored private var reviewRequest: UUID?
    @ObservationIgnored private var reviewWindow: NSWindow?
    @ObservationIgnored private var logWindow: NSWindow?
    var selectedLog: ServiceLogTarget?
    @ObservationIgnored private let defaults = UserDefaults.standard
    @ObservationIgnored private let favoriteStore = FavoriteStore.local()

    private enum Key {
        static let probe = "probeHTTP"
        static let ports = "ignoredPorts"
        static let processes = "ignoredProcesses"
        static let interval = "pollingInterval"
        static let notifications = "listenerCloseNotifications"
        static let favoritesOnly = "favoritesOnly"
        static let section = "listSection"
    }

    init() {
        defaults.register(defaults: [Key.probe: true])
        preferences = MenuPreferences(
            probeHttp: defaults.bool(forKey: Key.probe),
            ignoredPorts: (defaults.array(forKey: Key.ports) as? [Int] ?? []).compactMap(UInt16.init(exactly:)),
            ignoredProcesses: defaults.stringArray(forKey: Key.processes) ?? [],
            intervalSeconds: UInt32(exactly: defaults.integer(forKey: Key.interval)).flatMap { $0 > 0 ? $0 : nil }
        )
        notificationsEnabled = defaults.bool(forKey: Key.notifications)
        favoritesOnly = defaults.bool(forKey: Key.favoritesOnly)
        section = defaults.string(forKey: Key.section).flatMap(Section.init(rawValue:)) ?? .ports
        favorites = favoriteStore.favorites()
        let observer = SnapshotObserver(
            publish: { [weak self] state in
                DispatchQueue.main.async { [weak self] in self?.state = state }
            },
            publishEvents: { [weak self] events in
                DispatchQueue.main.async { [weak self] in self?.showClosureNotifications(events) }
            }
        )
        do {
            session = try startDaemon(observer: observer, preferences: preferences, trustKey: TrustKey.load())
        } catch {
            state = MenuState(snapshot: nil, scanFailed: true)
        }
    }

    /// Tracks each place the list is shown (the menu bar popover and the main window), so that
    /// closing one does not report the list as hidden while the other is still on screen.
    func setSurfaceVisible(_ surface: Surface, _ visible: Bool) {
        if visible { visibleSurfaces.insert(surface) } else { visibleSurfaces.remove(surface) }
        session?.setPopoverOpen(open: !visibleSurfaces.isEmpty)
    }

    func isVisible(_ surface: Surface) -> Bool {
        visibleSurfaces.contains(surface)
    }

    func isFavorite(scope: String, port: UInt16) -> Bool {
        favorites.contains { $0.scope == scope && $0.port == port }
    }

    func setFavorite(_ favorite: FavoritePort, on: Bool) {
        actionMessage = favoriteStore.setFavorite(favorite: favorite, on: on)
            ? nil : String(localized: "favorites.save-failed")
        syncFavorites()
    }

    /// A service is a favorite when every port it declares is: its star marks and unmarks them
    /// together, so the service and its ports share one favorite state.
    func isFavorite(service: ManifestService, scope: String) -> Bool {
        let ports = service.endpoints.map(\.port)
        return !ports.isEmpty && ports.allSatisfy { isFavorite(scope: scope, port: $0) }
    }

    /// Whether any port of the service is a favorite, for the favorites filter.
    func hasFavoritePort(service: ManifestService, scope: String) -> Bool {
        service.endpoints.contains { isFavorite(scope: scope, port: $0.port) }
    }

    func setFavorite(service: ManifestService, scope: String, project: String, on: Bool) {
        for port in Set(service.endpoints.map(\.port)) {
            setFavorite(
                FavoritePort(scope: scope, port: port, project: project, label: service.name, process: nil), on: on
            )
        }
    }

    /// The manifest service that declares `port`. A port that several services declare is
    /// ambiguous (validation allows it), so it matches none rather than an arbitrary one.
    func service(on port: UInt16, in manifest: ManifestView?) -> ManifestService? {
        let matches = manifest?.services.filter { $0.endpoints.contains { $0.port == port } } ?? []
        return matches.count == 1 ? matches[0] : nil
    }

    /// The name shown for a listener: the manifest service that declares its port, then the title
    /// of an agent's annotation, then the container or process name. The process name alone is
    /// rarely useful (`node` for every dev server).
    func displayName(_ row: PortRow, manifest: ManifestView?) -> String? {
        if let name = service(on: row.port, in: manifest)?.name, !name.isEmpty { return name }
        if let title = row.annotations.first?.title, !title.isEmpty { return title }
        return row.container?.name ?? row.processName
    }

    /// Refreshes the stored names of favorites that are listening and finds the closed ones. With
    /// no snapshot yet nothing is known, so nothing is reported closed.
    private func syncFavorites() {
        favorites = favoriteStore.favorites()
        guard let snapshot = state.snapshot else {
            closedFavorites = []
            return
        }
        var live: [FavoritePort] = []
        func add(_ rows: [PortRow], scope: String, project: String, manifest: ManifestView? = nil) {
            live += rows.map {
                FavoritePort(
                    scope: scope, port: $0.port, project: project,
                    label: displayName($0, manifest: manifest), process: $0.processName
                )
            }
        }
        for group in snapshot.projects {
            add(group.rows, scope: group.scope, project: group.name, manifest: group.manifest)
        }
        for group in snapshot.dockerGroups {
            let runtime = String(localized: group.runtime == .desktop ? "group.docker-desktop" : "group.orbstack")
            add(group.rows, scope: group.scope, project: group.composeProject ?? runtime)
        }
        add(snapshot.noProject, scope: favoriteScopeNoProject(), project: "")
        // Ports and processes the user chose to ignore are hidden from scans, not closed.
        closedFavorites = favoriteStore.sync(
            live: live, ignoredPorts: preferences.ignoredPorts, ignoredProcesses: preferences.ignoredProcesses
        )
        favorites = favoriteStore.favorites()
    }

    func stageManifestReview(root: String, revision: String) async -> Bool {
        actionMessage = nil
        guard let session, !approvingManifest else { return false }
        let request = UUID()
        reviewRequest = request
        do {
            let review = try await Task.detached {
                try session.reviewManifest(root: root, revision: revision)
            }.value
            guard reviewRequest == request else { return false }
            manifestReview = review
            return true
        } catch {
            if reviewRequest == request { showManifestError(error) }
            return false
        }
    }

    /// Records the user's choice to let the CLI and agents start, stop and restart the services
    /// of the approved revision. Only this in-app control can change it.
    func setExternalControl(root: String, revision: String, allowed: Bool) async {
        guard let session else { return }
        actionMessage = nil
        do {
            try await Task.detached {
                try session.setExternalControl(root: root, revision: revision, allowed: allowed)
            }.value
        } catch {
            showManifestError(error)
        }
    }

    func approveManifest(_ review: ManifestReview) async -> Bool {
        guard let session, !approvingManifest else { return false }
        approvingManifest = true
        defer { approvingManifest = false }
        actionMessage = nil
        do {
            try await Task.detached {
                try session.approveManifest(root: review.root, revision: review.revision)
            }.value
            manifestReview = nil
            return true
        } catch {
            showManifestError(error)
            return false
        }
    }

    func showManifestReview() {
        let window: NSWindow
        if let reviewWindow {
            window = reviewWindow
        } else {
            window = NSWindow(contentViewController: NSHostingController(rootView: ManifestReviewView(model: self)))
            window.isReleasedWhenClosed = false
            window.isRestorable = false
            window.title = String(localized: "manifest.review-title")
            window.setContentSize(NSSize(width: 550, height: 440))
            window.center()
            reviewWindow = window
        }
        NSApplication.shared.activate()
        window.makeKeyAndOrderFront(nil)
    }

    func closeManifestReview() {
        reviewWindow?.close()
        manifestReview = nil
    }

    func actOnService(root: String, service: ManifestService, revision: String, action: ServiceAction) async {
        let key = [root, service.id]
        guard let session, actingServices.insert(key).inserted else { return }
        defer { actingServices.remove(key) }
        actionMessage = nil
        let apps = runningAppNames()
        do {
            try await Task.detached(priority: .userInitiated) {
                try session.actOnService(root: root, id: service.id, revision: revision, action: action, runningApps: apps)
            }.value
        } catch {
            switch error {
            case ServiceError.Untrusted: actionMessage = String(localized: "manifest.review-stale")
            case ServiceError.DependencyUnavailable: actionMessage = String(localized: "service.dependency-unavailable")
            case ServiceError.AppUnavailable: actionMessage = String(localized: "service.app-unavailable")
            case ServiceError.Busy: actionMessage = String(localized: "service.busy-error")
            case ServiceError.CannotStop: actionMessage = String(localized: "service.cannot-stop")
            default: actionMessage = String(localized: "service.action-failed")
            }
        }
    }

    func showServiceLog(root: String, service: ManifestService) {
        selectedLog = ServiceLogTarget(root: root, id: service.id, name: service.name)
        let window: NSWindow
        if let logWindow {
            window = logWindow
        } else {
            window = NSWindow(contentViewController: NSHostingController(rootView: ServiceLogView(model: self)))
            window.isReleasedWhenClosed = false
            window.isRestorable = false
            window.title = String(localized: "service.logs-title")
            window.setContentSize(NSSize(width: 640, height: 430))
            window.center()
            logWindow = window
        }
        NSApplication.shared.activate()
        window.makeKeyAndOrderFront(nil)
    }

    func readServiceLog(_ target: ServiceLogTarget) async -> String? {
        guard let session else { return nil }
        return await Task.detached { try? session.serviceLog(root: target.root, id: target.id) }.value
    }

    func revealPanelValue(root: String, id: String) async -> String? {
        guard let session else { return nil }
        return await Task.detached { session.revealPanelValue(root: root, id: id) }.value
    }

    func revealAnnotationValue(id: String) async -> String? {
        guard let session else { return nil }
        return await Task.detached { session.revealAnnotationValue(id: id) }.value
    }

    private func showManifestError(_ error: Error) {
        switch error {
        case ManifestActionError.Stale: actionMessage = String(localized: "manifest.review-stale")
        default: actionMessage = String(localized: "manifest.store-unavailable")
        }
    }

    var probeHTTP: Bool {
        get { preferences.probeHttp }
        set { updatePreferences { $0.probeHttp = newValue } }
    }

    var pollingInterval: UInt32? {
        get { preferences.intervalSeconds }
        set { updatePreferences { $0.intervalSeconds = newValue } }
    }

    var notifyOnClose: Bool {
        get { notificationsEnabled }
        set { Task { await setNotificationsEnabled(newValue) } }
    }

    func updatePreferences(_ update: (inout MenuPreferences) -> Void) {
        update(&preferences)
        defaults.set(preferences.probeHttp, forKey: Key.probe)
        defaults.set(preferences.ignoredPorts.map(Int.init), forKey: Key.ports)
        defaults.set(preferences.ignoredProcesses, forKey: Key.processes)
        defaults.set(Int(preferences.intervalSeconds ?? 0), forKey: Key.interval)
        session?.setPreferences(preferences: preferences)
        syncFavorites()
    }

    private func setNotificationsEnabled(_ enabled: Bool) async {
        notificationPermissionFailed = false
        if enabled {
            requestingNotificationPermission = true
            defer { requestingNotificationPermission = false }
            let granted = try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert])
            guard granted == true else {
                notificationPermissionFailed = true
                return
            }
        }
        notificationsEnabled = enabled
        defaults.set(enabled, forKey: Key.notifications)
    }

    private func showClosureNotifications(_ events: [ListenerEvent]) {
        guard notificationsEnabled else { return }
        let closed = events.filter { $0.kind == .closed && $0.row.development }
        guard let first = closed.first else { return }
        let notification = UNMutableNotificationContent()
        notification.title = String(localized: "menu.title")
        notification.body = closed.count == 1
            ? String(format: String(localized: "notification.closed-port-format"), Int64(first.row.port))
            : String(format: String(localized: "notification.closed-listeners-format"), Int64(closed.count))
        let request = UNNotificationRequest(identifier: UUID().uuidString, content: notification, trigger: nil)
        UNUserNotificationCenter.current().add(request)
    }

    func open(_ row: PortRow, copy: Bool = false) {
        actionMessage = nil
        do {
            guard let address = try session?.open(id: row.id), let url = URL(string: address) else {
                actionMessage = String(localized: "action.unavailable")
                return
            }
            if copy {
                NSPasteboard.general.clearContents()
                actionMessage = NSPasteboard.general.setString(address, forType: .string)
                    ? String(localized: "action.copied") : String(localized: "action.unavailable")
            } else if !NSWorkspace.shared.open(url) {
                actionMessage = String(localized: "action.unavailable")
            }
        } catch {
            showActionError(error)
        }
    }

    func reveal(_ row: PortRow, inTerminal: Bool = false) async {
        actionMessage = nil
        do {
            guard let path = try session?.reveal(id: row.id) else { throw ActionError.Unavailable }
            try await revealFolder(path, inTerminal: inTerminal)
        } catch {
            showActionError(error)
        }
    }

    /// Opens or copies a link a manifest declares. Only `http` and `https` links, as the service's
    /// name link allows.
    func openLink(_ address: String, copy: Bool = false) {
        actionMessage = nil
        guard let url = Self.webLink(address) else {
            actionMessage = String(localized: "action.unavailable")
            return
        }
        if copy {
            NSPasteboard.general.clearContents()
            actionMessage = NSPasteboard.general.setString(address, forType: .string)
                ? String(localized: "action.copied") : String(localized: "action.unavailable")
        } else if !NSWorkspace.shared.open(url) {
            actionMessage = String(localized: "action.unavailable")
        }
    }

    static func webLink(_ address: String) -> URL? {
        guard let url = URL(string: address), url.host() != nil,
              ["http", "https"].contains(url.scheme?.lowercased() ?? "") else { return nil }
        return url
    }

    /// Shows a project's folder in Finder or opens it in Terminal.
    func revealProject(_ root: String, inTerminal: Bool = false) async {
        actionMessage = nil
        do {
            try await revealFolder(root, inTerminal: inTerminal)
        } catch {
            showActionError(error)
        }
    }

    private func revealFolder(_ path: String, inTerminal: Bool) async throws {
        let directory = URL(fileURLWithPath: path, isDirectory: true)
        guard (try? directory.resourceValues(forKeys: [.isDirectoryKey]).isDirectory) == true else {
            throw ActionError.Unavailable
        }
        let workspace = NSWorkspace.shared
        if inTerminal {
            // Pass a reference to the verified folder so a replacement at the path is not opened.
            guard let folder = (directory as NSURL).fileReferenceURL(),
                  (try? folder.resourceValues(forKeys: [.isDirectoryKey]).isDirectory) == true else {
                throw ActionError.Unavailable
            }
            let terminal = URL(fileURLWithPath: "/System/Applications/Utilities/Terminal.app", isDirectory: true)
            _ = try await workspace.open([folder], withApplicationAt: terminal, configuration: .init())
        } else {
            workspace.activateFileViewerSelecting([directory])
        }
    }

    func canStop(_ row: PortRow) -> Bool {
        let pid = row.processId.pid
        return !row.dockerForwarder && row.ownerUid == getuid() && getuid() != 0 && row.processId.start > 0
            && pid > 1 && pid != UInt32(getpid()) && !stopping.contains(pid)
    }

    func confirmStop(_ row: PortRow) async {
        guard let session, canStop(row) else { return }
        NSApplication.shared.activate()
        let alert = NSAlert()
        alert.alertStyle = .warning
        alert.messageText = String(localized: "stop.confirm-title")
        alert.informativeText = String(
            format: String(localized: "stop.confirm-message-format"),
            Int64(row.port), Int64(row.processId.pid)
        )
        alert.addButton(withTitle: String(localized: "action.cancel"))
        alert.addButton(withTitle: String(localized: "action.stop"))
        guard alert.runModal() == .alertSecondButtonReturn else { return }

        let pid = row.processId.pid
        actionMessage = nil
        stopping.insert(pid)
        defer { stopping.remove(pid) }
        do {
            try await Task.detached(priority: .userInitiated) { try session.stopListener(id: row.id) }.value
        } catch {
            showActionError(error)
        }
    }

    private func showActionError(_ error: Error) {
        switch error {
        case ActionError.Stale: actionMessage = String(localized: "action.stale")
        case ActionError.Denied: actionMessage = String(localized: "stop.denied")
        default: actionMessage = String(localized: "action.unavailable")
        }
    }
}

private final class SnapshotObserver: PortinelObserver {
    private let publish: @Sendable (MenuState) -> Void
    private let publishEvents: @Sendable ([ListenerEvent]) -> Void

    init(
        publish: @escaping @Sendable (MenuState) -> Void,
        publishEvents: @escaping @Sendable ([ListenerEvent]) -> Void
    ) {
        self.publish = publish
        self.publishEvents = publishEvents
    }

    func stateChanged(state: MenuState) {
        publish(state)
    }

    func eventsReceived(events: [ListenerEvent]) {
        publishEvents(events)
    }

    func runningApps() -> [String] {
        runningAppNames()
    }
}

/// Names and bundle identifiers matched against a service's `requires_app`.
/// `NSWorkspace.runningApplications` is safe to read from any thread.
private func runningAppNames() -> [String] {
    NSWorkspace.shared.runningApplications.filter { !$0.isTerminated }.flatMap { app in
        var names = [app.localizedName, app.bundleIdentifier].compactMap { $0 }
        if app.bundleIdentifier == "com.docker.docker" { names.append("Docker") }
        return names
    }
}

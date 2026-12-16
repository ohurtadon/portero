import AppKit
import SwiftUI

struct MenuPopover: View {
    let model: MenuModel
    @State private var showsSystem = false
    @State private var listHeight: CGFloat = Self.maxListHeight
    @Environment(\.openSettings) private var openSettings

    private static let maxListHeight: CGFloat = 420

    private var state: MenuState { model.state }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            header
            Divider()
            content
            Divider()
            HStack {
                Button("action.settings", systemImage: "gearshape") {
                    NSApplication.shared.activate()
                    openSettings()
                }
                Spacer()
                Button("action.quit") { NSApplication.shared.terminate(nil) }
            }
            .controlSize(.small)
            .padding(.horizontal, 16)
            .padding(.vertical, 10)
        }
        .frame(width: 408)
    }

    private var header: some View {
        HStack(spacing: 10) {
            Image("PortinelMark")
                .resizable()
                .scaledToFit()
                .frame(width: 24, height: 27)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text("menu.title")
                    .font(.headline)
                if state.scanFailed, state.snapshot != nil {
                    Text("scan.stale")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
                if let message = model.actionMessage {
                    Text(verbatim: message)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }
            Spacer(minLength: 8)
            Picker(selection: Binding(get: { model.section }, set: { model.section = $0 })) {
                Text("section.ports").tag(MenuModel.Section.ports)
                Text("section.services").tag(MenuModel.Section.services)
            } label: {
                Text("section.title")
            }
            .pickerStyle(.segmented)
            .labelsHidden()
            .fixedSize()
            .controlSize(.small)
            Toggle(isOn: Binding(get: { model.favoritesOnly }, set: { model.favoritesOnly = $0 })) {
                Label("favorites.title", systemImage: model.favoritesOnly ? "star.fill" : "star")
            }
            .toggleStyle(.button)
            .labelStyle(.iconOnly)
            .controlSize(.small)
            .help(Text(model.favoritesOnly ? "favorites.show-all" : "favorites.show-only"))
        }
        .padding(16)
    }

    @ViewBuilder
    private var content: some View {
        if let snapshot = state.snapshot {
            switch model.section {
            case .ports: ports(snapshot)
            case .services: services(snapshot)
            }
        } else if state.scanFailed {
            message("scan.unavailable", symbol: "exclamationmark.circle")
        } else {
            HStack(spacing: 8) {
                ProgressView().controlSize(.small)
                Text("scan.waiting")
                    .foregroundStyle(.secondary)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(20)
        }
    }

    /// What is listening now, grouped by project, container runtime, no project and system. A port
    /// a manifest service declares is named after that service; the services themselves are in the
    /// Services view.
    @ViewBuilder
    private func ports(_ snapshot: MenuSnapshot) -> some View {
        let projects = snapshot.projects.filter { shows($0.rows, scope: $0.scope) }
        let dockerGroups = snapshot.dockerGroups.filter { shows($0.rows, scope: $0.scope) }
        let noProject = visible(snapshot.noProject, scope: favoriteScopeNoProject())
        let hasNoProject = !noProject.isEmpty || !closed(favoriteScopeNoProject()).isEmpty
        let system = model.favoritesOnly ? [] : snapshot.system
        let known = Set(snapshot.projects.map(\.scope) + snapshot.dockerGroups.map(\.scope) + [favoriteScopeNoProject()])
        let orphans = orphanClosedScopes(excluding: known)
        if projects.isEmpty && dockerGroups.isEmpty && !hasNoProject && system.isEmpty && orphans.isEmpty {
            message(model.favoritesOnly ? "empty.favorites" : "empty.ports",
                    symbol: model.favoritesOnly ? "star" : "network")
        } else {
            list {
                ForEach(projects, id: \.root) { group in
                    VStack(alignment: .leading, spacing: 6) {
                        projectTitle(group)
                        rows(group.rows, scope: group.scope, project: group.name, root: group.root, manifest: group.manifest)
                    }
                }
                ForEach(dockerGroups, id: \.id) { group in
                    VStack(alignment: .leading, spacing: 6) {
                        HStack(alignment: .firstTextBaseline) {
                            let runtime: LocalizedStringKey = group.runtime == .desktop
                                ? "group.docker-desktop" : "group.orbstack"
                            if let project = group.composeProject {
                                Text(verbatim: project)
                                    .font(.subheadline.weight(.semibold))
                                Text(runtime)
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            } else {
                                Text(runtime).font(.subheadline.weight(.semibold))
                            }
                        }
                        rows(
                            group.rows, scope: group.scope,
                            project: group.composeProject ?? String(localized: group.runtime == .desktop
                                ? "group.docker-desktop" : "group.orbstack")
                        )
                    }
                }
                if hasNoProject {
                    VStack(alignment: .leading, spacing: 6) {
                        Text("group.no-project")
                            .font(.subheadline.weight(.semibold))
                        rows(snapshot.noProject, scope: favoriteScopeNoProject(), project: "")
                    }
                }
                // Closed favorites whose project has no listener left.
                ForEach(orphans, id: \.scope) { orphan in
                    VStack(alignment: .leading, spacing: 6) {
                        Text(verbatim: orphan.project)
                            .font(.subheadline.weight(.semibold))
                        rows([], scope: orphan.scope, project: orphan.project)
                    }
                }
                if !system.isEmpty {
                    DisclosureGroup(isExpanded: $showsSystem) {
                        rows(system, scope: nil, project: "")
                            .padding(.top, 6)
                    } label: {
                        HStack {
                            Text("group.system")
                                .font(.subheadline.weight(.semibold))
                            Text(verbatim: system.count.formatted())
                                .font(.caption.monospacedDigit())
                                .foregroundStyle(.secondary)
                        }
                    }
                }
            }
        }
    }

    /// The projects with a `portinel.json`: trust status, the CLI and agent control permission, and
    /// each declared service with its state and actions, then the manifest's panels.
    @ViewBuilder
    private func services(_ snapshot: MenuSnapshot) -> some View {
        let projects = snapshot.projects.filter { group in
            guard let manifest = group.manifest else { return false }
            return !model.favoritesOnly
                || !ManifestSection.visibleServices(manifest, scope: group.scope, model: model).isEmpty
        }
        if projects.isEmpty {
            message(model.favoritesOnly ? "empty.favorite-services" : "empty.services",
                    symbol: model.favoritesOnly ? "star" : "shippingbox")
        } else {
            list {
                ForEach(projects, id: \.root) { group in
                    if let manifest = group.manifest {
                        VStack(alignment: .leading, spacing: 6) {
                            projectTitle(group)
                            ManifestSection(
                                root: group.root, scope: group.scope, project: group.name,
                                manifest: manifest, model: model
                            )
                        }
                    }
                }
            }
        }
    }

    /// A project's name and branch, with the path as their tooltip. In the Services view the
    /// manifest's controls follow at the end of the line.
    private func projectTitle(_ group: MenuGroup) -> some View {
        HStack(alignment: .firstTextBaseline) {
            // The path is the tooltip of the name and branch only: on the whole block it would
            // cover the tooltips of the buttons inside it.
            Group {
                Text(verbatim: group.name)
                    .font(.subheadline.weight(.semibold))
                if let branch = group.branch {
                    Text(verbatim: branch)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }
            }
            .help(Text(verbatim: group.root))
            if model.section == .services, let manifest = group.manifest {
                Spacer()
                ManifestHeader(root: group.root, manifest: manifest, model: model)
            }
        }
    }

    private func list<Content: View>(@ViewBuilder _ items: () -> Content) -> some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                items()
            }
            .padding(16)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(GeometryReader { proxy in
                Color.clear.preference(key: ListHeightKey.self, value: proxy.size.height)
            })
        }
        .onPreferenceChange(ListHeightKey.self) { if $0 > 0 { listHeight = $0 } }
        // A bare ScrollView has no ideal height inside a MenuBarExtra window and
        // collapses to zero, so size it to its content, capped at maxListHeight.
        .frame(height: min(listHeight, Self.maxListHeight))
    }

    /// Live rows to list: all of them, or only the favorites when the filter is on.
    private func visible(_ entries: [PortRow], scope: String) -> [PortRow] {
        model.favoritesOnly ? entries.filter { model.isFavorite(scope: scope, port: $0.port) } : entries
    }

    private func closed(_ scope: String) -> [FavoritePort] {
        model.closedFavorites.filter { $0.scope == scope }
    }

    /// Whether a project or container group has a port to show, live or a closed favorite.
    private func shows(_ entries: [PortRow], scope: String) -> Bool {
        !visible(entries, scope: scope).isEmpty || !closed(scope).isEmpty
    }

    /// Scopes that hold closed favorites but no group in the snapshot, in a stable order.
    private func orphanClosedScopes(excluding known: Set<String>) -> [FavoritePort] {
        var seen = Set<String>()
        return model.closedFavorites.filter { !known.contains($0.scope) && seen.insert($0.scope).inserted }
    }

    private func message(_ key: LocalizedStringKey, symbol: String) -> some View {
        Label { Text(key) } icon: { Image(systemName: symbol) }
            .foregroundStyle(.secondary)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(20)
    }

    private func rows(
        _ entries: [PortRow], scope: String?, project: String, root: String? = nil, manifest: ManifestView? = nil
    ) -> some View {
        VStack(spacing: 0) {
            ForEach(scope.map { visible(entries, scope: $0) } ?? entries, id: \.id) { row in
                VStack(alignment: .leading, spacing: 0) {
                HStack(spacing: 8) {
                    ListenerRow(row: row, name: model.displayName(row, manifest: manifest))
                    if let root, let manifest {
                        ServiceRowAction(
                            root: root, manifest: manifest, service: model.service(on: row.port, in: manifest),
                            model: model
                        )
                    }
                    if let scope {
                        let name = model.displayName(row, manifest: manifest)
                        FavoriteButton(isFavorite: model.isFavorite(scope: scope, port: row.port)) { on in
                            model.setFavorite(
                                FavoritePort(
                                    scope: scope, port: row.port, project: project, label: name, process: row.processName
                                ), on: on
                            )
                        }
                    }
                    Menu {
                        Button("action.open", systemImage: "arrow.up.right.square") { model.open(row) }
                            .disabled(row.loopbackUrl == nil)
                        Button("action.copy-url", systemImage: "link") { model.open(row, copy: true) }
                            .disabled(row.loopbackUrl == nil)
                        Divider()
                        Button("action.reveal", systemImage: "folder") { Task { await model.reveal(row) } }
                            .disabled(row.directory == nil)
                        Button("action.terminal", systemImage: "terminal") {
                            Task { await model.reveal(row, inTerminal: true) }
                        }
                        .disabled(row.directory == nil)
                        Divider()
                        Button("action.stop", systemImage: "stop.circle", role: .destructive) {
                            Task { await model.confirmStop(row) }
                        }
                        .disabled(!model.canStop(row))
                    } label: {
                        Image(systemName: "ellipsis.circle")
                    }
                    .menuStyle(.borderlessButton)
                    .menuIndicator(.hidden)
                    .fixedSize()
                    .accessibilityLabel(Text("action.listener-menu"))
                    .disabled(state.scanFailed)
                }
                if !row.annotations.isEmpty {
                    AnnotationList(annotations: row.annotations, model: model)
                }
                }
            }
            if let scope {
                ForEach(closed(scope), id: \.port) { favorite in
                    HStack(spacing: 8) {
                        ClosedFavoriteRow(favorite: favorite, name: favorite.label)
                        if manifest != nil {
                            // Same width as the Restart button of a live row.
                            Image(systemName: "arrow.clockwise").padding(.horizontal, 1).hidden()
                        }
                        FavoriteButton(isFavorite: true) { on in model.setFavorite(favorite, on: on) }
                        // Same width as the menu button of a live row, so the columns line up.
                        Image(systemName: "ellipsis.circle").padding(.horizontal, 3).hidden()
                    }
                }
            }
        }
    }
}

private struct MenuSurfaceKey: EnvironmentKey {
    static let defaultValue = MenuModel.Surface.popover
}

extension EnvironmentValues {
    /// Which surface (menu bar popover or main window) the view is shown in.
    var menuSurface: MenuModel.Surface {
        get { self[MenuSurfaceKey.self] }
        set { self[MenuSurfaceKey.self] = newValue }
    }
}

private struct ListHeightKey: PreferenceKey {
    static let defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) { value = nextValue() }
}

private struct ListenerRow: View {
    let row: PortRow
    /// Name to show, chosen by the model (see `MenuModel.displayName`).
    let name: String?

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text(verbatim: String(row.port))
                .font(.system(.callout, design: .monospaced).weight(.medium))
                .frame(width: 54, alignment: .leading)
            VStack(alignment: .leading, spacing: 2) {
                if let name {
                    Text(verbatim: name)
                        .help(Text(verbatim: row.processName ?? name))
                } else {
                    Text("row.unknown-process")
                }
                if let image = row.container?.image {
                    Text(verbatim: image)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .help(Text(verbatim: image))
                }
                if let title = row.httpTitle {
                    Text(verbatim: title)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .help(Text(verbatim: title))
                }
            }
            .lineLimit(1)
            .frame(maxWidth: .infinity, alignment: .leading)
            if let status = row.httpStatus {
                HStack(spacing: 3) {
                    Text("row.http")
                    Text(verbatim: String(status)).monospacedDigit()
                }
                // A 404 on `/` means the server is up and has no route there, so it is not a warning.
                .foregroundStyle(status >= 400 && status != 404 ? Color.orange : Color.secondary)
            } else {
                Text("row.listening")
                    .foregroundStyle(.secondary)
            }
        }
        .font(.caption)
        .padding(.vertical, 6)
        .accessibilityElement(children: .combine)
    }
}

private struct FavoriteButton: View {
    let isFavorite: Bool
    let toggle: (Bool) -> Void

    var body: some View {
        Button {
            toggle(!isFavorite)
        } label: {
            Image(systemName: isFavorite ? "star.fill" : "star")
                .foregroundStyle(isFavorite ? Color.yellow : Color.secondary)
        }
        .buttonStyle(.borderless)
        .help(Text(isFavorite ? "favorites.remove" : "favorites.add"))
        .accessibilityLabel(Text(isFavorite ? "favorites.remove" : "favorites.add"))
    }
}

/// A favorite that is not listening: dimmed, with a "Closed" status in place of the HTTP one.
private struct ClosedFavoriteRow: View {
    let favorite: FavoritePort
    let name: String?

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text(verbatim: String(favorite.port))
                .font(.system(.callout, design: .monospaced).weight(.medium))
                .frame(width: 54, alignment: .leading)
            Group {
                if let name {
                    Text(verbatim: name)
                } else {
                    Text("row.unknown-process")
                }
            }
            .lineLimit(1)
            .frame(maxWidth: .infinity, alignment: .leading)
            Text("row.closed")
        }
        .font(.caption)
        .foregroundStyle(.secondary)
        .padding(.vertical, 6)
        .accessibilityElement(children: .combine)
    }
}

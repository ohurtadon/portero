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
            Image("PorteroMark")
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
        }
        .padding(16)
    }

    @ViewBuilder
    private var content: some View {
        if let snapshot = state.snapshot {
            if snapshot.projects.isEmpty && snapshot.dockerGroups.isEmpty
                && snapshot.noProject.isEmpty && snapshot.system.isEmpty {
                message("empty.ports", symbol: "network")
            } else {
                ScrollView {
                    VStack(alignment: .leading, spacing: 16) {
                        ForEach(snapshot.projects, id: \.root) { group in
                            VStack(alignment: .leading, spacing: 6) {
                                HStack(alignment: .firstTextBaseline) {
                                    Text(verbatim: group.name)
                                        .font(.subheadline.weight(.semibold))
                                    if let branch = group.branch {
                                        Text(verbatim: branch)
                                            .font(.caption)
                                            .foregroundStyle(.secondary)
                                            .lineLimit(1)
                                    }
                                }
                                if let manifest = group.manifest {
                                    ManifestSection(root: group.root, manifest: manifest, model: model)
                                }
                                rows(group.rows)
                            }
                            .help(Text(verbatim: group.root))
                        }
                        ForEach(snapshot.dockerGroups, id: \.id) { group in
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
                                rows(group.rows)
                            }
                        }
                        if !snapshot.noProject.isEmpty {
                            VStack(alignment: .leading, spacing: 6) {
                                Text("group.no-project")
                                    .font(.subheadline.weight(.semibold))
                                rows(snapshot.noProject)
                            }
                        }
                        if !snapshot.system.isEmpty {
                            DisclosureGroup(isExpanded: $showsSystem) {
                                rows(snapshot.system)
                                    .padding(.top, 6)
                            } label: {
                                HStack {
                                    Text("group.system")
                                        .font(.subheadline.weight(.semibold))
                                    Text(verbatim: snapshot.system.count.formatted())
                                        .font(.caption.monospacedDigit())
                                        .foregroundStyle(.secondary)
                                }
                            }
                        }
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

    private func message(_ key: LocalizedStringKey, symbol: String) -> some View {
        Label { Text(key) } icon: { Image(systemName: symbol) }
            .foregroundStyle(.secondary)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(20)
    }

    private func rows(_ entries: [PortRow]) -> some View {
        VStack(spacing: 0) {
            ForEach(entries, id: \.id) { row in
                VStack(alignment: .leading, spacing: 0) {
                HStack(spacing: 8) {
                    ListenerRow(row: row)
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

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text(verbatim: String(row.port))
                .font(.system(.callout, design: .monospaced).weight(.medium))
                .frame(width: 54, alignment: .leading)
            VStack(alignment: .leading, spacing: 2) {
                if let name = row.container?.name ?? row.processName {
                    Text(verbatim: name)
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
                .foregroundStyle(status >= 400 ? Color.orange : Color.secondary)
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

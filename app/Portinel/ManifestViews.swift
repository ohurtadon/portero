import AppKit
import SwiftUI

struct ManifestSection: View {
    let root: String
    /// Favorites scope and display name of the project, to mark a service as a favorite.
    let scope: String
    let project: String
    let manifest: ManifestView
    let model: MenuModel

    /// Services to list: all of them, or only the favorites when the filter is on.
    static func visibleServices(_ manifest: ManifestView, scope: String, model: MenuModel) -> [ManifestService] {
        model.favoritesOnly
            ? manifest.services.filter { model.hasFavoritePort(service: $0, scope: scope) } : manifest.services
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            // A manifest Portinel cannot use says why in words; the other states are the title
            // row's shield.
            if manifest.status == .invalid {
                Text("manifest.invalid").foregroundStyle(.secondary)
            } else if manifest.status == .storeUnavailable {
                Text("manifest.store-unavailable").foregroundStyle(.secondary)
            }
            if let location = manifest.invalidLocation {
                HStack(spacing: 5) {
                    Text(verbatim: location.field).monospaced()
                    if let line = location.line, let column = location.column {
                        Text(verbatim: String(format: String(localized: "manifest.error-location-format"), line, column))
                    }
                }
                .foregroundStyle(.secondary)
            }
            ForEach(Self.visibleServices(manifest, scope: scope, model: model), id: \.id) { service in
                VStack(alignment: .leading, spacing: 4) {
                    HStack(alignment: .firstTextBaseline) {
                        if let url = service.url {
                            ManifestLink(label: service.name, address: url).fontWeight(.medium)
                        } else {
                            Text(verbatim: service.name).fontWeight(.medium)
                        }
                        Spacer()
                        Text(serviceStatus(service.state)).foregroundStyle(.secondary)
                        let favorite = model.isFavorite(service: service, scope: scope)
                        if !service.endpoints.isEmpty {
                            Button {
                                model.setFavorite(service: service, scope: scope, project: project, on: !favorite)
                            } label: {
                                Image(systemName: favorite ? "star.fill" : "star")
                                    .foregroundStyle(favorite ? Color.yellow : Color.secondary)
                            }
                            .buttonStyle(.borderless)
                            .help(Text(favorite ? "favorites.remove" : "favorites.add"))
                            .accessibilityLabel(Text(favorite ? "favorites.remove" : "favorites.add"))
                        }
                        serviceMenu(service)
                    }
                    ForEach(service.endpoints, id: \.id) { endpoint in
                        HStack(alignment: .firstTextBaseline, spacing: 6) {
                            Circle()
                                .fill(endpoint.listening ? Color.green : Color.secondary)
                                .frame(width: 5, height: 5)
                                .accessibilityHidden(true)
                            if let url = endpoint.url {
                                ManifestLink(label: endpoint.name, address: url)
                            } else if !endpoint.id.isEmpty {
                                Text(verbatim: endpoint.name)
                            }
                            Text(verbatim: String(endpoint.port)).monospacedDigit()
                            Text(endpoint.listening ? "row.listening" : "manifest.no-listener")
                                .foregroundStyle(.secondary)
                        }
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            ForEach(model.favoritesOnly ? [] : manifest.panels, id: \.id) { panel in
                DisclosureGroup {
                    if panel.unavailable {
                        Text("manifest.panel-unavailable").foregroundStyle(.secondary)
                    }
                    ForEach(Array(panel.blocks.enumerated()), id: \.offset) { _, block in
                        PanelBlockView(block: block, model: model) { id in
                            await model.revealPanelValue(root: root, id: id)
                        }
                        .padding(.top, 4)
                    }
                } label: {
                    Text(verbatim: panel.title)
                }
            }
        }
        .font(.caption)
        .controlSize(.small)
    }

    private func serviceStatus(_ state: ServiceState) -> LocalizedStringKey {
        switch state {
        case .stopped: "service.stopped"
        case .running: "service.running"
        case .partial: "service.partial"
        case .busy: "service.busy"
        }
    }

    /// The actions of a service, in the same kind of menu as a port row's: its link, the project's
    /// folder, the service actions and its logs. Each one is enabled only when it applies; Start,
    /// Stop and Restart also need an approved manifest.
    private func serviceMenu(_ service: ManifestService) -> some View {
        let busy = service.state == .busy || model.actingServices.contains([root, service.id])
        let actionable = !busy && !model.state.scanFailed && manifest.status == .trusted
        let up = service.state == .running || service.state == .partial
        let link = (service.url ?? service.endpoints.lazy.compactMap(\.url).first).flatMap {
            MenuModel.webLink($0) == nil ? nil : $0
        }
        return Menu {
            Button("action.open", systemImage: "arrow.up.right.square") { link.map { model.openLink($0) } }
                .disabled(link == nil)
            Button("action.copy-url", systemImage: "link") { link.map { model.openLink($0, copy: true) } }
                .disabled(link == nil)
            Divider()
            Button("action.reveal", systemImage: "folder") { Task { await model.revealProject(root) } }
            Button("action.terminal", systemImage: "terminal") {
                Task { await model.revealProject(root, inTerminal: true) }
            }
            Divider()
            Button("manifest.start", systemImage: "play.circle") { run(service, action: .start) }
                .disabled(!actionable || service.state != .stopped)
            Button("service.restart", systemImage: "arrow.clockwise") { run(service, action: .restart) }
                .disabled(!actionable || !up || !service.canStop)
            Button("manifest.stop", systemImage: "stop.circle", role: .destructive) { run(service, action: .stop) }
                .disabled(!actionable || !up || !service.canStop)
            Divider()
            Button("service.logs", systemImage: "doc.text") { model.showServiceLog(root: root, service: service) }
                .disabled(!service.hasLogs)
        } label: {
            Image(systemName: "ellipsis.circle")
        }
        .menuStyle(.borderlessButton)
        .menuIndicator(.hidden)
        .fixedSize()
        .accessibilityLabel(Text("service.menu"))
    }

    private func run(_ service: ManifestService, action: ServiceAction) {
        guard manifest.status == .trusted, let revision = manifest.revision else { return }
        Task { await model.actOnService(root: root, service: service, revision: revision, action: action) }
    }
}

/// The manifest controls at the end of a project's title row: Review while the manifest needs
/// approval, the CLI and agent control switch of a trusted manifest (blue when on), and the trust
/// status as a shield whose tooltip names it.
struct ManifestHeader: View {
    let root: String
    let manifest: ManifestView
    let model: MenuModel

    var body: some View {
        HStack(spacing: 8) {
            if let revision = manifest.revision, manifest.status == .untrusted || manifest.status == .changed {
                Button("manifest.review-action") {
                    Task {
                        if await model.stageManifestReview(root: root, revision: revision) {
                            model.showManifestReview()
                        }
                    }
                }
                .controlSize(.small)
            }
            if manifest.status == .trusted, let revision = manifest.revision {
                let allowed = manifest.externalControl
                Button {
                    Task { await model.setExternalControl(root: root, revision: revision, allowed: !allowed) }
                } label: {
                    Image(systemName: "dot.radiowaves.left.and.right")
                        .foregroundStyle(allowed ? Color.blue : Color.secondary)
                }
                .buttonStyle(.borderless)
                .help(Text(allowed ? "manifest.external-control-on" : "manifest.external-control-off"))
                .accessibilityLabel(Text("manifest.external-control"))
                .accessibilityAddTraits(allowed ? [.isToggle, .isSelected] : .isToggle)
            }
            Image(systemName: symbol)
                .foregroundStyle(manifest.status == .changed ? Color.orange : Color.secondary)
                .help(Text(status))
                .accessibilityLabel(Text(status))
        }
    }

    private var symbol: String {
        switch manifest.status {
        case .trusted: "checkmark.shield"
        case .changed: "exclamationmark.shield"
        case .invalid, .storeUnavailable: "xmark.shield"
        case .untrusted: "shield"
        }
    }

    private var status: LocalizedStringKey {
        switch manifest.status {
        case .untrusted: "manifest.untrusted"
        case .trusted: "manifest.trusted"
        case .changed: "manifest.changed"
        case .invalid: "manifest.invalid"
        case .storeUnavailable: "manifest.store-unavailable"
        }
    }
}

/// Renders one typed block as native text. Secret values are fetched only on Reveal.
struct PanelBlockView: View {
    let block: PanelBlock
    let model: MenuModel
    let reveal: @MainActor (String) async -> String?

    var body: some View {
        switch block {
        case .text(let value):
            Text(verbatim: value)
        case .kv(let rows):
            Grid(alignment: .leading, horizontalSpacing: 8, verticalSpacing: 3) {
                ForEach(Array(rows.enumerated()), id: \.offset) { _, row in
                    GridRow {
                        ForEach(Array(row.enumerated()), id: \.offset) { _, value in
                            Text(verbatim: value)
                        }
                    }
                }
            }
        case .table(let columns, let rows):
            ScrollView(.horizontal) {
                Grid(alignment: .leading, horizontalSpacing: 10, verticalSpacing: 4) {
                    GridRow {
                        ForEach(Array(columns.enumerated()), id: \.offset) { _, label in
                            Text(verbatim: label).fontWeight(.semibold)
                        }
                    }
                    ForEach(Array(rows.enumerated()), id: \.offset) { _, row in
                        GridRow {
                            ForEach(Array(row.enumerated()), id: \.offset) { _, cell in
                                switch cell {
                                case .text(let value): Text(verbatim: value)
                                case .hidden(let id): PanelSecretValue(id: id, model: model, reveal: reveal).id(id)
                                }
                            }
                        }
                    }
                }
            }
        case .link(let label, let address):
            ManifestLink(label: label, address: address)
        case .badge(let text, let tone):
            Label { Text(verbatim: text) } icon: { Image(systemName: badgeSymbol(tone)) }
                .foregroundStyle(.secondary)
        case .secret(let label, let id):
            HStack {
                Text(verbatim: label)
                PanelSecretValue(id: id, model: model, reveal: reveal).id(id)
            }
        }
    }

    private func badgeSymbol(_ tone: PanelTone) -> String {
        switch tone {
        case .info: "info.circle"
        case .ok: "checkmark.circle"
        case .warn: "exclamationmark.triangle"
        case .error: "xmark.circle"
        }
    }
}

/// Agent annotations on a listener, labeled with their origin.
/// The Restart button of a listening port row, acting on the manifest service that declares the
/// port. It is disabled, not hidden, while the manifest is not approved, and it keeps its width
/// when there is nothing to offer so the columns of the rows line up. A service that is not up
/// is started from its own block, which also lists the closed favorites.
struct ServiceRowAction: View {
    let root: String
    let manifest: ManifestView
    let service: ManifestService?
    let model: MenuModel

    var body: some View {
        if let service, service.state != .stopped, service.state != .busy, service.canStop {
            let busy = model.actingServices.contains([root, service.id])
            let approved = manifest.status == .trusted && manifest.revision != nil
            Button {
                guard approved, let revision = manifest.revision else { return }
                Task { await model.actOnService(root: root, service: service, revision: revision, action: .restart) }
            } label: {
                Image(systemName: "arrow.clockwise")
            }
            .buttonStyle(.borderless)
            .disabled(busy || model.state.scanFailed || !approved)
            .help(approved ? Text("service.restart") : Text("manifest.untrusted"))
            .accessibilityLabel(Text("service.restart"))
        } else {
            Image(systemName: "arrow.clockwise").padding(.horizontal, 1).hidden().accessibilityHidden(true)
        }
    }
}

struct AnnotationList: View {
    let annotations: [MenuAnnotation]
    let model: MenuModel

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            ForEach(Array(annotations.enumerated()), id: \.offset) { _, annotation in
                VStack(alignment: .leading, spacing: 3) {
                    HStack(alignment: .firstTextBaseline, spacing: 6) {
                        Text(verbatim: annotation.title).fontWeight(.medium)
                        Text(verbatim: String(format: String(localized: "annotation.origin-format"), annotation.origin))
                            .foregroundStyle(.secondary)
                    }
                    .lineLimit(1)
                    ForEach(Array(annotation.blocks.enumerated()), id: \.offset) { _, block in
                        PanelBlockView(block: block, model: model) { id in
                            await model.revealAnnotationValue(id: id)
                        }
                    }
                }
            }
        }
        .font(.caption)
        .controlSize(.small)
        .padding(.leading, 62)
        .padding(.bottom, 6)
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

struct ServiceLogTarget: Equatable {
    let root: String
    let id: String
    let name: String
}

struct ServiceLogView: View {
    let model: MenuModel
    @State private var contents: String?
    @State private var refresh = 0

    var body: some View {
        if let target = model.selectedLog {
            VStack(alignment: .leading, spacing: 10) {
                HStack {
                    Text(verbatim: target.name).font(.headline)
                    Spacer()
                    Button("service.refresh-logs", systemImage: "arrow.clockwise") { refresh += 1 }
                }
                Divider()
                ScrollView([.vertical, .horizontal]) {
                    if let contents {
                        Text(verbatim: contents).font(.system(.caption, design: .monospaced))
                            .textSelection(.enabled)
                    } else {
                        Text("service.logs-unavailable").foregroundStyle(.secondary)
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            }
            .padding(16)
            .frame(minWidth: 440, minHeight: 280)
            .task(id: LogRequest(target: target, refresh: refresh)) {
                contents = nil
                let latest = await model.readServiceLog(target)
                if !Task.isCancelled { contents = latest }
            }
        }
    }

    private struct LogRequest: Equatable {
        let target: ServiceLogTarget
        let refresh: Int
    }
}

private struct ManifestLink: View {
    let label: String
    let address: String

    var body: some View {
        if let target = URL(string: address), let host = target.host(),
           ["http", "https"].contains(target.scheme?.lowercased() ?? "") {
            Link(destination: target) {
                Text(verbatim: label)
                if !["localhost", "127.0.0.1", "::1", "[::1]"].contains(host.lowercased()) {
                    Text(verbatim: host).foregroundStyle(.secondary)
                }
            }
        } else {
            Text(verbatim: label)
        }
    }
}

private struct PanelSecretValue: View {
    let id: String
    let model: MenuModel
    let reveal: @MainActor (String) async -> String?
    @Environment(\.menuSurface) private var surface
    @State private var value: String?
    @State private var request: Task<Void, Never>?

    var body: some View {
        HStack(spacing: 5) {
            if let value {
                Text(verbatim: value).monospaced()
                Button("manifest.copy-value") {
                    NSPasteboard.general.clearContents()
                    NSPasteboard.general.setString(value, forType: .string)
                }
                Button("manifest.hide") { self.value = nil }
            } else {
                Button("manifest.reveal") {
                    request?.cancel()
                    request = Task {
                        let revealed = await reveal(id)
                        if !Task.isCancelled { value = revealed }
                    }
                }
            }
        }
        .onDisappear {
            request?.cancel()
            value = nil
        }
        // Per surface, not combined: dismissing the popover must hide its revealed values even
        // while the window is still open, because MenuBarExtra keeps dismissed content mounted.
        .onChange(of: model.isVisible(surface)) {
            if !model.isVisible(surface) {
                request?.cancel()
                value = nil
            }
        }
    }
}

struct ManifestReviewView: View {
    let model: MenuModel

    var body: some View {
        if let review = model.manifestReview {
            VStack(alignment: .leading, spacing: 12) {
                Text(verbatim: review.location)
                    .font(.headline)
                    .textSelection(.enabled)
                Text("manifest.review-explanation")
                if review.hiddenChange {
                    Label("manifest.hidden-change", systemImage: "exclamationmark.triangle")
                        .foregroundStyle(.orange)
                }
                Divider()
                ScrollView {
                    VStack(alignment: .leading, spacing: 12) {
                        ForEach(review.entries, id: \.id) { entry in
                            VStack(alignment: .leading, spacing: 5) {
                                HStack {
                                    Text(verbatim: entry.id).font(.headline)
                                    if review.previouslyApproved && !entry.changed {
                                        Text("manifest.unchanged").foregroundStyle(.secondary)
                                    }
                                }
                                if entry.changed, let previous = entry.previous {
                                    summary(previous, label: "manifest.previous")
                                }
                                if let current = entry.current {
                                    execution(current)
                                } else {
                                    Text("manifest.removed").foregroundStyle(.secondary)
                                }
                            }
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                if let error = model.actionMessage {
                    Text(verbatim: error).foregroundStyle(.secondary)
                }
                Divider()
                HStack {
                    Spacer()
                    Button("action.cancel") { model.closeManifestReview() }
                        .keyboardShortcut(.cancelAction)
                    Button("manifest.approve") {
                        Task {
                            if await model.approveManifest(review) { model.closeManifestReview() }
                        }
                    }
                    .disabled(model.approvingManifest)
                }
            }
            .padding(18)
            .frame(minWidth: 440, minHeight: 310)
        }
    }

    /// The exact fields that will run, already escaped by the Rust layer.
    private func execution(_ entry: ReviewedExecution) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            Text("manifest.current").fontWeight(.semibold)
            LabeledContent("manifest.kind") { Text(entry.stack ? "manifest.stack" : "manifest.process") }
            LabeledContent("manifest.directory") { exact(entry.directory) }
            LabeledContent("manifest.start") { exact(entry.start) }
            if let stop = entry.stop { LabeledContent("manifest.stop") { exact(stop) } }
            if !entry.environment.isEmpty {
                LabeledContent("manifest.environment") {
                    VStack(alignment: .leading, spacing: 2) {
                        ForEach(entry.environment, id: \.name) { variable in
                            exact("\(variable.name)=\(variable.value)")
                        }
                    }
                }
            }
        }
        .font(.caption)
        .padding(8)
        .background(.quaternary, in: RoundedRectangle(cornerRadius: 6))
    }

    private func exact(_ value: String) -> some View {
        Text(verbatim: value).monospaced().textSelection(.enabled)
    }

    private func summary(_ entry: ExecutionSummary, label: LocalizedStringKey) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(label).fontWeight(.semibold)
            LabeledContent("manifest.kind") { Text(entry.stack ? "manifest.stack" : "manifest.process") }
            LabeledContent("manifest.directory") { Text(verbatim: entry.directory).monospaced() }
            LabeledContent("manifest.start") { arguments(entry.start) }
            if let stop = entry.stop { LabeledContent("manifest.stop") { arguments(stop) } }
            if !entry.environmentKeys.isEmpty {
                LabeledContent("manifest.environment-keys") { Text(verbatim: entry.environmentKeys.joined(separator: ", ")) }
            }
        }
        .font(.caption)
        .padding(8)
        .background(.quaternary, in: RoundedRectangle(cornerRadius: 6))
    }

    private func arguments(_ values: [String]) -> some View {
        let encoded = (try? JSONEncoder().encode(values)).flatMap { String(data: $0, encoding: .utf8) }
        return Text(verbatim: encoded ?? "").monospaced().textSelection(.enabled)
    }
}

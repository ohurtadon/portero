import AppKit
import SwiftUI

struct ManifestSection: View {
    let root: String
    let manifest: ManifestView
    let model: MenuModel

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Label(status, systemImage: manifest.status == .trusted ? "checkmark.shield" : "shield")
                    .foregroundStyle(manifest.status == .changed ? Color.orange : Color.secondary)
                Spacer()
                if let revision = manifest.revision, manifest.status == .untrusted || manifest.status == .changed {
                    Button("manifest.review-action") {
                        Task {
                            if await model.stageManifestReview(root: root, revision: revision) {
                                model.showManifestReview()
                            }
                        }
                    }
                }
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
            ForEach(manifest.services, id: \.id) { service in
                VStack(alignment: .leading, spacing: 4) {
                    if let url = service.url {
                        ManifestLink(label: service.name, address: url).fontWeight(.medium)
                    } else {
                        Text(verbatim: service.name).fontWeight(.medium)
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
            ForEach(manifest.panels, id: \.id) { panel in
                DisclosureGroup {
                    if panel.unavailable {
                        Text("manifest.panel-unavailable").foregroundStyle(.secondary)
                    }
                    ForEach(Array(panel.blocks.enumerated()), id: \.offset) { _, block in
                        panelBlock(block)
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

    private var status: LocalizedStringKey {
        switch manifest.status {
        case .untrusted: "manifest.untrusted"
        case .trusted: "manifest.trusted"
        case .changed: "manifest.changed"
        case .invalid: "manifest.invalid"
        case .storeUnavailable: "manifest.store-unavailable"
        }
    }

    @ViewBuilder private func panelBlock(_ block: PanelBlock) -> some View {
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
                                case .hidden(let id): PanelSecretValue(root: root, id: id, model: model).id(id)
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
                PanelSecretValue(root: root, id: id, model: model).id(id)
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
    let root: String
    let id: String
    let model: MenuModel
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
                        let revealed = await model.revealPanelValue(root: root, id: id)
                        if !Task.isCancelled { value = revealed }
                    }
                }
            }
        }
        .onDisappear {
            request?.cancel()
            value = nil
        }
        .onChange(of: model.popoverOpen) {
            if !model.popoverOpen {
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
                Text(verbatim: review.root)
                    .font(.headline)
                    .textSelection(.enabled)
                Text("manifest.review-explanation")
                Divider()
                ScrollView {
                    VStack(alignment: .leading, spacing: 12) {
                        ForEach(changedIDs(in: review), id: \.self) { id in
                            VStack(alignment: .leading, spacing: 5) {
                                Text(verbatim: id).font(.headline)
                                if let previous = review.previous?.first(where: { $0.id == id }) {
                                    summary(previous, label: "manifest.previous")
                                }
                                if let current = review.current.first(where: { $0.id == id }) {
                                    summary(current, label: "manifest.current")
                                } else {
                                    Text("manifest.removed").foregroundStyle(.secondary)
                                }
                            }
                        }
                        if review.previous != nil && changedIDs(in: review).isEmpty {
                            Text("manifest.hidden-change").foregroundStyle(.secondary)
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

    private func changedIDs(in review: ManifestReview) -> [String] {
        let previous = review.previous ?? []
        return Set((previous + review.current).map(\.id)).sorted().filter { id in
            previous.first { $0.id == id } != review.current.first { $0.id == id }
        }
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

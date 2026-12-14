import AppKit
import ServiceManagement
import SwiftUI

struct PreferencesView: View {
    @Bindable var model: MenuModel
    @State private var ignoredPorts = ""
    @State private var ignoredProcesses = ""
    @State private var invalidPorts = false
    @State private var loginStatus = SMAppService.mainApp.status
    @State private var openAtLogin = false
    @State private var loginError = false
    @State private var commandLineStatus = CommandLineTool.standard.status
    @State private var commandLineProblem: CommandLineProblem?

    private enum CommandLineProblem: Equatable {
        case failed
        case needsAdministrator(command: String)
    }

    private let intervals: [UInt32] = [1, 2, 5, 10, 15, 30, 60]

    var body: some View {
        Form {
            Section("settings.general") {
                Toggle("settings.login", isOn: $openAtLogin)
                    .onChange(of: openAtLogin) {
                        if openAtLogin != loginRegistered { setLoginItem(openAtLogin) }
                    }
                if loginStatus == .requiresApproval {
                    Button("settings.login-approval") { SMAppService.openSystemSettingsLoginItems() }
                }
                if loginError {
                    Text("settings.login-error").foregroundStyle(.secondary)
                }
                Toggle("settings.notifications", isOn: $model.notifyOnClose)
                .disabled(model.requestingNotificationPermission)
                if model.notificationPermissionFailed {
                    Text("settings.notification-error").foregroundStyle(.secondary)
                }
            }

            Section("settings.cli") {
                Text(commandLineMessage)
                    .foregroundStyle(commandLineStatus == .installed ? .primary : .secondary)
                switch commandLineProblem {
                case .failed:
                    Text("settings.cli-error").foregroundStyle(.red)
                case .needsAdministrator(let command):
                    Text("settings.cli-needs-administrator").foregroundStyle(.secondary)
                    Text(verbatim: command)
                        .font(.system(.caption, design: .monospaced))
                        .textSelection(.enabled)
                    Button("settings.cli-copy") {
                        NSPasteboard.general.clearContents()
                        NSPasteboard.general.setString(command, forType: .string)
                    }
                case nil:
                    EmptyView()
                }
                switch commandLineStatus {
                case .notInstalled:
                    Button("settings.cli-install") { changeCommandLine(install: true) }
                case .staleLink:
                    Button("settings.cli-update") { changeCommandLine(install: true) }
                case .installed:
                    Button("settings.cli-remove") { changeCommandLine(install: false) }
                case .unavailable, .temporaryLocation, .occupied:
                    EmptyView()
                }
            }

            Section("settings.scanning") {
                Toggle("settings.probe-http", isOn: $model.probeHTTP)
                Picker("settings.interval", selection: $model.pollingInterval) {
                    Text("settings.interval-adaptive").tag(nil as UInt32?)
                    ForEach(intervals, id: \.self) { seconds in
                        Text(Duration.seconds(Int64(seconds)).formatted(.units(allowed: [.seconds])))
                            .tag(Optional(seconds))
                    }
                }
            }

            Section("settings.filters") {
                TextField("settings.ignored-ports", text: $ignoredPorts)
                    .onChange(of: ignoredPorts) { invalidPorts = false }
                    .onSubmit(applyFilters)
                TextField("settings.ignored-processes", text: $ignoredProcesses)
                    .onSubmit(applyFilters)
                Text("settings.filters-hint")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                if invalidPorts {
                    Text("settings.invalid-ports").foregroundStyle(.red)
                }
                Button("settings.apply-filters", action: applyFilters)
                    .disabled(!filtersChanged)
            }
        }
        .formStyle(.grouped)
        .frame(width: 490)
        .onAppear {
            loadFilters()
            refreshLoginItem()
            commandLineStatus = CommandLineTool.standard.status
        }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            refreshLoginItem()
            commandLineStatus = CommandLineTool.standard.status
        }
        // The user may have run the shown command in Terminal; once the link changes the message is stale.
        .onChange(of: commandLineStatus) { commandLineProblem = nil }
    }

    private var commandLineMessage: LocalizedStringKey {
        switch commandLineStatus {
        case .unavailable: "settings.cli-unavailable"
        case .temporaryLocation: "settings.cli-temporary-location"
        case .notInstalled: "settings.cli-not-installed"
        case .installed: "settings.cli-installed"
        case .staleLink: "settings.cli-stale"
        case .occupied: "settings.cli-occupied"
        }
    }

    private func changeCommandLine(install: Bool) {
        let tool = CommandLineTool.standard
        do {
            if install { try tool.install() } else { try tool.remove() }
            commandLineProblem = nil
        } catch CommandLineTool.InstallError.needsAdministrator {
            commandLineProblem = .needsAdministrator(
                command: install ? tool.manualCommand : tool.manualRemoveCommand)
        } catch {
            commandLineProblem = .failed
        }
        commandLineStatus = tool.status
    }

    private var loginRegistered: Bool {
        loginStatus == .enabled || loginStatus == .requiresApproval
    }

    private var filtersChanged: Bool {
        ignoredPorts != model.preferences.ignoredPorts.map(String.init).joined(separator: ", ")
            || ignoredProcesses != model.preferences.ignoredProcesses.joined(separator: ", ")
    }

    private func loadFilters() {
        ignoredPorts = model.preferences.ignoredPorts.map(String.init).joined(separator: ", ")
        ignoredProcesses = model.preferences.ignoredProcesses.joined(separator: ", ")
        invalidPorts = false
    }

    private func applyFilters() {
        let parts = entries(in: ignoredPorts)
        let ports = parts.compactMap { UInt16($0).flatMap { $0 > 0 ? $0 : nil } }
        guard ports.count == parts.count else {
            invalidPorts = true
            return
        }
        let processes = entries(in: ignoredProcesses)
        model.updatePreferences {
            $0.ignoredPorts = Array(Set(ports)).sorted()
            $0.ignoredProcesses = processes
        }
        loadFilters()
    }

    private func entries(in list: String) -> [String] {
        list.split(separator: ",")
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
    }

    private func setLoginItem(_ enabled: Bool) {
        let service = SMAppService.mainApp
        do {
            if enabled {
                try service.register()
            } else {
                try service.unregister()
            }
            loginError = false
        } catch {
            loginError = service.status != .requiresApproval || !enabled
        }
        refreshLoginItem()
    }

    private func refreshLoginItem() {
        loginStatus = SMAppService.mainApp.status
        openAtLogin = loginRegistered
    }
}

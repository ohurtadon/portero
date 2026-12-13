import AppKit
import ServiceManagement
import SwiftUI

struct PreferencesView: View {
    let model: MenuModel
    @State private var ignoredPorts = ""
    @State private var ignoredProcesses = ""
    @State private var invalidPorts = false
    @State private var loginStatus = SMAppService.mainApp.status
    @State private var loginError = false

    private let intervals: [UInt32] = [1, 2, 5, 10, 15, 30, 60]

    var body: some View {
        Form {
            Section("settings.general") {
                Toggle("settings.login", isOn: Binding(
                    get: { loginStatus == .enabled || loginStatus == .requiresApproval },
                    set: setLoginItem
                ))
                if loginStatus == .requiresApproval {
                    Button("settings.login-approval") { SMAppService.openSystemSettingsLoginItems() }
                }
                if loginError {
                    Text("settings.login-error").foregroundStyle(.secondary)
                }
                Toggle("settings.notifications", isOn: Binding(
                    get: { model.notificationsEnabled },
                    set: { enabled in Task { await model.setNotificationsEnabled(enabled) } }
                ))
                .disabled(model.requestingNotificationPermission)
                if model.notificationPermissionFailed {
                    Text("settings.notification-error").foregroundStyle(.secondary)
                }
            }

            Section("settings.scanning") {
                Toggle("settings.probe-http", isOn: Binding(
                    get: { model.preferences.probeHttp },
                    set: { enabled in model.updatePreferences { $0.probeHttp = enabled } }
                ))
                Picker("settings.interval", selection: Binding(
                    get: { model.preferences.intervalSeconds },
                    set: { interval in model.updatePreferences { $0.intervalSeconds = interval } }
                )) {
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
        .onAppear(perform: loadFilters)
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            loginStatus = SMAppService.mainApp.status
        }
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
        loginStatus = service.status
    }
}

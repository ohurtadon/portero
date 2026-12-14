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
        }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            refreshLoginItem()
        }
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

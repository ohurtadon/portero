import Foundation

/// Links the `portero` command bundled in the app (`Contents/Helpers/portero`) into a
/// directory on the user's `PATH`. It only ever creates, replaces or removes a symbolic link
/// that points at a Portero helper: a regular file or a link to anything else is left alone.
struct CommandLineTool {
    enum Status: Equatable {
        /// This build does not contain the command (development builds).
        case unavailable
        case notInstalled
        /// The link points at this app's helper.
        case installed
        /// The link points at another copy of the Portero helper, for example an app that was moved.
        case staleLink
        /// Something else already uses the name; Portero never replaces it.
        case occupied
    }

    enum InstallError: Error, Equatable {
        case unavailable
        case occupied
        /// The directory is not writable by the user. The manual command is the way forward.
        case needsAdministrator
        case failed
    }

    static let helperSuffix = "/Contents/Helpers/portero"

    let helper: URL
    let link: URL
    private let fileManager: FileManager

    /// The helper inside the running app and the conventional link location.
    static var standard: CommandLineTool {
        CommandLineTool(
            helper: Bundle.main.bundleURL.appendingPathComponent("Contents/Helpers/portero"),
            link: URL(fileURLWithPath: "/usr/local/bin/portero")
        )
    }

    init(helper: URL, link: URL, fileManager: FileManager = .default) {
        self.helper = helper
        self.link = link
        self.fileManager = fileManager
    }

    var status: Status {
        guard fileManager.isExecutableFile(atPath: helper.path) else { return .unavailable }
        // `attributesOfItem` does not follow symbolic links, so a dangling link still shows up.
        guard let attributes = try? fileManager.attributesOfItem(atPath: link.path) else {
            return .notInstalled
        }
        guard attributes[.type] as? FileAttributeType == .typeSymbolicLink,
            let destination = try? fileManager.destinationOfSymbolicLink(atPath: link.path)
        else { return .occupied }
        let target = URL(fileURLWithPath: destination, relativeTo: link.deletingLastPathComponent())
            .standardizedFileURL.path
        if target == helper.standardizedFileURL.path { return .installed }
        return target.hasSuffix(Self.helperSuffix) ? .staleLink : .occupied
    }

    func install() throws {
        switch status {
        case .unavailable: throw InstallError.unavailable
        case .occupied: throw InstallError.occupied
        case .installed: return
        case .staleLink: try remove()
        case .notInstalled: break
        }
        do {
            try fileManager.createDirectory(
                at: link.deletingLastPathComponent(), withIntermediateDirectories: true)
            try fileManager.createSymbolicLink(at: link, withDestinationURL: helper)
        } catch {
            throw Self.isPermissionError(error) ? InstallError.needsAdministrator : InstallError.failed
        }
    }

    func remove() throws {
        guard status == .installed || status == .staleLink else { return }
        do {
            try fileManager.removeItem(at: link)
        } catch {
            throw Self.isPermissionError(error) ? InstallError.needsAdministrator : InstallError.failed
        }
    }

    /// The command to run in Terminal when the app cannot write to the link's directory.
    var manualCommand: String {
        let directory = Self.shellQuoted(link.deletingLastPathComponent().path)
        return "sudo mkdir -p \(directory) && sudo ln -sf \(Self.shellQuoted(helper.path)) \(Self.shellQuoted(link.path))"
    }

    /// The command to run in Terminal when the app cannot remove the link.
    var manualRemoveCommand: String { "sudo rm \(Self.shellQuoted(link.path))" }

    /// Single quotes make every character literal; an embedded quote closes, escapes and reopens.
    static func shellQuoted(_ value: String) -> String {
        "'" + value.replacingOccurrences(of: "'", with: "'\\''") + "'"
    }

    private static func isPermissionError(_ error: Error) -> Bool {
        let nsError = error as NSError
        if nsError.domain == NSCocoaErrorDomain {
            return nsError.code == NSFileWriteNoPermissionError || nsError.code == NSFileWriteVolumeReadOnlyError
        }
        if nsError.domain == NSPOSIXErrorDomain {
            return nsError.code == Int(EACCES) || nsError.code == Int(EPERM) || nsError.code == Int(EROFS)
        }
        return false
    }
}

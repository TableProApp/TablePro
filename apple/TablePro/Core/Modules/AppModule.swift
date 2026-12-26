import Foundation

enum AppModule: String, CaseIterable, Sendable {
    case routineDebugger
    case liveMessages
    case compareSync
    case terminal

    var title: String {
        switch self {
        case .routineDebugger: String(localized: "Routine Debugger")
        case .liveMessages: String(localized: "Live Messages")
        case .compareSync: String(localized: "Compare & Sync")
        case .terminal: String(localized: "Terminal")
        }
    }

    var summary: String {
        switch self {
        case .routineDebugger: String(localized: "Step through PL/pgSQL and PL/SQL routines with breakpoints.")
        case .liveMessages: String(localized: "Watch PostgreSQL notifications, Redis channels and Kafka topics as messages arrive.")
        case .compareSync: String(localized: "Compare structure or data between two connections and generate the sync script.")
        case .terminal: String(localized: "Open a shell, or a connection in its own command-line client, in a tab.")
        }
    }

    // Compare & Sync is a Pro feature with no other way in, so a Mac that never touched the switch still offers it.
    var isOnByDefault: Bool {
        switch self {
        case .compareSync: true
        case .routineDebugger, .liveMessages, .terminal: false
        }
    }

    var defaultsKey: String {
        "com.TablePro.modules.\(rawValue).enabled"
    }

    static func enabledModules(in defaults: UserDefaults) -> Set<AppModule> {
        Set(allCases.filter { (defaults.object(forKey: $0.defaultsKey) as? Bool) ?? $0.isOnByDefault })
    }

    // For value types that cannot reach the main actor; reads the same keys `AppModuleSettings` writes.
    static func storedEnabledModules() -> Set<AppModule> {
        enabledModules(in: AppStorageEnvironment.shared.defaults)
    }
}

extension Notification.Name {
    // Posted after the new state is stored; `object` is the `AppModule` that changed.
    static let appModulesDidChange = Notification.Name("AppModulesDidChange")
}

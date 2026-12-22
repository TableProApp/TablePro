import Foundation

struct CassandraConnectTimeout: Equatable, Sendable {
    struct NativeConfiguration: Equatable, Sendable {
        let connectMilliseconds: UInt32
        let resolveMilliseconds: UInt32
        let waitMicroseconds: UInt64
    }

    static let defaultMilliseconds = 10_000

    let milliseconds: UInt32

    init(additionalFields: [String: String]) {
        milliseconds = UInt32(PluginConnectTimeout.milliseconds(in: additionalFields, default: Self.defaultMilliseconds))
    }

    init(milliseconds: Int) {
        self.milliseconds = UInt32(PluginConnectTimeout.clamped(milliseconds))
    }

    var nativeConfiguration: NativeConfiguration {
        NativeConfiguration(
            connectMilliseconds: milliseconds,
            resolveMilliseconds: milliseconds,
            waitMicroseconds: UInt64(milliseconds) * 1_000
        )
    }
}

struct CassandraConnectDeadline: Sendable {
    private let expiresAt: TimeInterval

    init(timeout: CassandraConnectTimeout, now: TimeInterval = ProcessInfo.processInfo.systemUptime) {
        expiresAt = now + TimeInterval(timeout.milliseconds) / 1_000
    }

    func remainingMilliseconds(now: TimeInterval = ProcessInfo.processInfo.systemUptime) -> UInt32? {
        let remaining = Int(((expiresAt - now) * 1_000).rounded(.up))
        guard remaining > 0 else { return nil }
        return UInt32(min(remaining, PluginConnectTimeout.maximumMilliseconds))
    }

    func awsSessionBudget(
        now: TimeInterval = ProcessInfo.processInfo.systemUptime
    ) -> PluginAWSConnectSessionBudget? {
        PluginAWSConnectSessionBudget(expiresAtUptime: expiresAt, now: now)
    }
}

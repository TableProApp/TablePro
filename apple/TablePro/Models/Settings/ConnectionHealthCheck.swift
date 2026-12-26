import Foundation
import TableProFFI

// Every check is a real query, so a steady heartbeat keeps a serverless database awake and billing (#2700).
internal enum ConnectionHealthCheck: Int, Codable, CaseIterable, Identifiable, Sendable {
    // 30 was the default before Automatic and is stored on Macs where nobody chose it, so a chosen 30 seconds is -30.
    case automatic = 30
    case every30Seconds = -30
    case every5Minutes = 300
    case every15Minutes = 900
    case onDemand = 0

    internal static let fixedIntervals: [ConnectionHealthCheck] = [.every30Seconds, .every5Minutes, .every15Minutes]

    internal var id: Int { rawValue }

    internal var title: String {
        switch self {
        case .automatic: return String(localized: "Automatic")
        case .every30Seconds: return String(localized: "Every 30 seconds")
        case .every5Minutes: return String(localized: "Every 5 minutes")
        case .every15Minutes: return String(localized: "Every 15 minutes")
        case .onDemand: return String(localized: "Only when used")
        }
    }

    // Nil starts no monitor at all, rather than one with a long interval that still wakes up.
    internal func interval(forHost host: String) -> Duration? {
        switch self {
        case .automatic: return hostSuspendsWhenIdle(host: host) ? nil : .seconds(30)
        case .every30Seconds: return .seconds(30)
        case .every5Minutes: return .seconds(300)
        case .every15Minutes: return .seconds(900)
        case .onDemand: return nil
        }
    }

    // How long an answer stays believable whatever the poll rate; on long intervals and on demand it makes
    // the first action after a quiet spell verify before it runs.
    internal static let freshness: Duration = .seconds(300)

    // The shortest idle time Neon lets a compute be suspended after.
    private static let suspendingFreshness: Duration = .seconds(60)

    internal static func freshness(forHost host: String) -> Duration {
        hostSuspendsWhenIdle(host: host) ? suspendingFreshness : freshness
    }

    internal static func isFresh(_ lastVerifiedAt: Date, within freshness: Duration, now: Date = Date()) -> Bool {
        now.timeIntervalSince(lastVerifiedAt) < TimeInterval(freshness.components.seconds)
    }
}

import Foundation

public enum WritePermission: Sendable {
    case proceed
    case requiresConfirmation
    case blocked
}

// The Mac's six levels. The three iOS had first keep the raw values stored defaults and older builds read; the other
// three take the Mac's.
public enum SafeModeLevel: String, Sendable, CaseIterable, Identifiable {
    case off = "off"
    case confirmWrites = "confirmWrites"
    case confirmAll = "alertFull"
    case confirmWritesWithProof = "safeMode"
    case confirmAllWithProof = "safeModeFull"
    case readOnly = "readOnly"

    // A value no level here knows, such as a newer build's, reads as Read-Only rather than as a looser level.
    public init(wireValue: String?, isReadOnly: Bool) {
        guard let wireValue else {
            self = isReadOnly ? .readOnly : .off
            return
        }
        if let level = SafeModeLevel(rawValue: wireValue) {
            self = level
            return
        }
        switch wireValue {
        case "silent": self = .off
        case "alert": self = .confirmWrites
        default: self = .readOnly
        }
    }

    public var id: String { rawValue }

    // What the Mac stores and syncs, and both apps' bundles and links carry.
    public var wireValue: String {
        switch self {
        case .off: "silent"
        case .confirmWrites: "alert"
        case .confirmAll, .confirmWritesWithProof, .confirmAllWithProof, .readOnly: rawValue
        }
    }

    // The closest level the previous stable iOS build reads: it has no case for the other three, and asks before a write
    // for every level that asks.
    public var previousStableValue: String {
        switch self {
        case .off, .confirmWrites, .readOnly: rawValue
        case .confirmAll, .confirmWritesWithProof, .confirmAllWithProof: SafeModeLevel.confirmWrites.rawValue
        }
    }

    public var blocksWrites: Bool { self == .readOnly }

    // Asks before a statement that changes data.
    public var requiresConfirmation: Bool {
        switch self {
        case .confirmWrites, .confirmAll, .confirmWritesWithProof, .confirmAllWithProof: true
        case .off, .readOnly: false
        }
    }

    // Asks before a read as well.
    public var confirmsReads: Bool {
        self == .confirmAll || self == .confirmAllWithProof
    }

    // After the confirmation, the device owner authenticates before the statement runs.
    public var asksForProof: Bool {
        self == .confirmWritesWithProof || self == .confirmAllWithProof
    }

    public var writePermission: WritePermission {
        if blocksWrites { return .blocked }
        if requiresConfirmation { return .requiresConfirmation }
        return .proceed
    }

    public func permission(writes: Bool) -> WritePermission {
        if writes { return writePermission }
        return confirmsReads ? .requiresConfirmation : .proceed
    }
}

extension SafeModeLevel: Codable {
    public init(from decoder: Decoder) throws {
        self.init(wireValue: try decoder.singleValueContainer().decode(String.self), isReadOnly: false)
    }
}

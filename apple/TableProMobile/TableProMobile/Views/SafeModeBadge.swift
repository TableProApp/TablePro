import Foundation
import TableProModels
import TableProUIModels

nonisolated enum SafeModeBadgeTint: Equatable, Sendable {
    case blocked
    case cautioned
}

nonisolated struct SafeModeBadge: Equatable, Sendable {
    let symbolName: String
    let title: String
    let tint: SafeModeBadgeTint

    // Named as the picker names the level; `proof` names the choice that checks it's you.
    init?(level: SafeModeLevel, proof: DeviceOwnerProof) {
        guard level != .off else { return nil }
        title = SafeModePresentation(storedValue: level.wireValue).tile.title(proof: proof)
        if level.blocksWrites {
            symbolName = "lock.fill"
            tint = .blocked
        } else {
            symbolName = "shield.fill"
            tint = .cautioned
        }
    }
}

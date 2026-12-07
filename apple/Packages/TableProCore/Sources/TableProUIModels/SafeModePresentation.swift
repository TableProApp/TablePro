import Foundation

// The four choices a Safe Mode picker shows. Each Ask tile has two stored levels, told apart by the every-statement switch.
public enum SafeModeTile: String, CaseIterable, Hashable, Sendable, Identifiable {
    case off
    case askFirst
    case askWithProof
    case readOnly

    public var id: String { rawValue }

    public var asks: Bool {
        self == .askFirst || self == .askWithProof
    }

    // Named for what a `.deviceOwnerAuthentication` prompt asks on this device, as System Settings names its pane.
    public func title(proof: DeviceOwnerProof) -> String {
        switch self {
        case .off: String(localized: "Off")
        case .askFirst: String(localized: "Ask First")
        case .askWithProof: proof.askTitle
        case .readOnly: String(localized: "Read-Only")
        }
    }

    public func detail(asksForEveryStatement: Bool) -> String {
        switch (self, asksForEveryStatement) {
        case (.off, _): String(localized: "Runs statements without asking.")
        case (.askFirst, false): String(localized: "Asks before a statement that changes data.")
        case (.askFirst, true): String(localized: "Asks before every statement.")
        case (.askWithProof, false): String(localized: "Asks before a change, then checks it's you.")
        case (.askWithProof, true): String(localized: "Asks before every statement, then checks it's you.")
        case (.readOnly, _): String(localized: "Blocks statements that change data.")
        }
    }

    public func symbolName(proof: DeviceOwnerProof) -> String {
        switch self {
        case .off: "shield.slash"
        case .askFirst: "hand.raised"
        case .askWithProof: proof.symbolName
        case .readOnly: "lock"
        }
    }
}

// What a `.deviceOwnerAuthentication` prompt asks for: biometry when it is set up and not locked out, and the device's
// password or passcode either way.
public struct DeviceOwnerProof: Hashable, Sendable {
    public enum Biometry: Hashable, Sendable {
        case touchID
        case faceID
        case opticID
    }

    public enum Secret: Hashable, Sendable {
        case password
        case passcode
    }

    public let biometry: Biometry?
    public let secret: Secret

    public init(biometry: Biometry?, secret: Secret) {
        self.biometry = biometry
        self.secret = secret
    }

    fileprivate var askTitle: String {
        switch (biometry, secret) {
        case (nil, .password): String(localized: "Ask with Password")
        case (.touchID, .password): String(localized: "Ask with Touch ID or Password")
        case (.faceID, .password): String(localized: "Ask with Face ID or Password")
        case (.opticID, .password): String(localized: "Ask with Optic ID or Password")
        case (nil, .passcode): String(localized: "Ask with Passcode")
        case (.touchID, .passcode): String(localized: "Ask with Touch ID or Passcode")
        case (.faceID, .passcode): String(localized: "Ask with Face ID or Passcode")
        case (.opticID, .passcode): String(localized: "Ask with Optic ID or Passcode")
        }
    }

    fileprivate var symbolName: String {
        switch biometry {
        case .touchID: "touchid"
        case .faceID: "faceid"
        case .opticID: "opticid"
        case nil: "key"
        }
    }
}

// A stored Safe Mode level as a tile and the switch. The six stored values map one to one, so a picker never widens or
// narrows what another app or build stored.
public struct SafeModePresentation: Hashable, Sendable {
    public let tile: SafeModeTile
    public let asksForEveryStatement: Bool

    public static var everyStatementTitle: String {
        String(localized: "Ask for every statement, not only changes")
    }

    // Weakest first, the order both apps keep the stored levels in.
    public static let storedValues = ["silent", "alert", "alertFull", "safeMode", "safeModeFull", "readOnly"]

    public static let all: [SafeModePresentation] = storedValues.map(SafeModePresentation.init(storedValue:))

    public init(tile: SafeModeTile, asksForEveryStatement: Bool = false) {
        self.tile = tile
        self.asksForEveryStatement = tile.asks && asksForEveryStatement
    }

    // A value no build here knows, such as a newer build's level, reads as the strictest, never as a looser one.
    public init(storedValue: String) {
        switch storedValue {
        case "silent": self.init(tile: .off)
        case "alert": self.init(tile: .askFirst)
        case "alertFull": self.init(tile: .askFirst, asksForEveryStatement: true)
        case "safeMode": self.init(tile: .askWithProof)
        case "safeModeFull": self.init(tile: .askWithProof, asksForEveryStatement: true)
        default: self.init(tile: .readOnly)
        }
    }

    public var storedValue: String {
        switch (tile, asksForEveryStatement) {
        case (.off, _): "silent"
        case (.askFirst, false): "alert"
        case (.askFirst, true): "alertFull"
        case (.askWithProof, false): "safeMode"
        case (.askWithProof, true): "safeModeFull"
        case (.readOnly, _): "readOnly"
        }
    }

    public var detail: String {
        tile.detail(asksForEveryStatement: asksForEveryStatement)
    }

    // One line for a stored level where no switch is shown beside it, such as a policy's minimum.
    public func name(proof: DeviceOwnerProof) -> String {
        let title = tile.title(proof: proof)
        guard asksForEveryStatement else { return title }
        return String(format: String(localized: "%@, for every statement"), title)
    }
}

// What a floor leaves open. A floor orders the stored levels, but the tiles and the switch cross that order: Ask First
// for every statement can be open while Ask First for changes only is not.
public struct SafeModeOptions: Hashable, Sendable {
    public let allowed: Set<SafeModePresentation>

    public init(allowedStoredValues: some Sequence<String>) {
        allowed = Set(allowedStoredValues.map(SafeModePresentation.init(storedValue:)))
    }

    public func offers(_ tile: SafeModeTile) -> Bool {
        allowed.contains { $0.tile == tile }
    }

    // The switch moves between the two levels of the chosen Ask tile, so it is open only when both are.
    public func offersEveryStatementSwitch(at current: SafeModePresentation) -> Bool {
        current.tile.asks
            && allowed.contains(SafeModePresentation(tile: current.tile, asksForEveryStatement: !current.asksForEveryStatement))
    }

    // The switch keeps its place where the floor allows it, else the tile takes the level the floor leaves open.
    public func choosing(_ tile: SafeModeTile, asksForEveryStatement: Bool) -> SafeModePresentation? {
        let kept = SafeModePresentation(tile: tile, asksForEveryStatement: asksForEveryStatement)
        if allowed.contains(kept) {
            return kept
        }
        let other = SafeModePresentation(tile: tile, asksForEveryStatement: !asksForEveryStatement)
        return allowed.contains(other) ? other : nil
    }

    public func settingEveryStatement(_ on: Bool, at current: SafeModePresentation) -> SafeModePresentation? {
        guard current.tile.asks else { return nil }
        let next = SafeModePresentation(tile: current.tile, asksForEveryStatement: on)
        return allowed.contains(next) ? next : nil
    }
}

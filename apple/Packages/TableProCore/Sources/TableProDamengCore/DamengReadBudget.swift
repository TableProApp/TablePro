public struct DamengReadBudget: Equatable, Sendable {
    private var remaining: Int?

    public init(byteLimit: Int?) {
        remaining = byteLimit
    }

    // Zero means no limit to the bridge, so a spent budget asks for one byte.
    public var bridgeByteLimit: Int {
        remaining.map { max($0, 1) } ?? 0
    }

    public mutating func spend(_ bytes: Int) {
        remaining = remaining.map { max($0 - bytes, 0) }
    }
}

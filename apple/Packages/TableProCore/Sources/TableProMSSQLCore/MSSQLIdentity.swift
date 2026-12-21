import Foundation

public struct MSSQLIdentity: Sendable, Equatable {
    public let seed: String
    public let increment: String

    public init(seed: String, increment: String) {
        self.seed = seed
        self.increment = increment
    }

    public static let serverDefault = MSSQLIdentity(seed: "1", increment: "1")

    public var specification: String { "\(seed),\(increment)" }

    public var clause: String? {
        MSSQLDefinitionText.isIdentitySpecification(specification) ? "IDENTITY(\(specification))" : nil
    }

    // ALTER COLUMN has no IDENTITY clause and DBCC CHECKIDENT moves only the current value, so the rest of such an edit
    // would save without it. Nil stands for a plain column.
    public static func changeRefusal(from old: MSSQLIdentity?, to new: MSSQLIdentity?) -> MSSQLDefinitionRefusal? {
        guard old != new else { return nil }
        guard old != nil, new != nil else {
            return MSSQLDefinitionRefusal(reason: String(
                localized: "SQL Server cannot add IDENTITY to an existing column or remove it from one."
            ))
        }
        return MSSQLDefinitionRefusal(reason: String(
            localized: "SQL Server cannot change the seed or increment of an existing IDENTITY column."
        ))
    }
}

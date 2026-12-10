import Foundation

public enum StructureColumnField: String, Sendable, CaseIterable {
    case name
    case type
    case nullable
    case defaultValue
    case onUpdate
    case primaryKey
    case autoIncrement
    case comment
    case charset
    case collation
    case generated
    case generationExpression

    public var displayName: String {
        switch self {
        case .name: String(localized: "Name")
        case .type: String(localized: "Type")
        case .nullable: String(localized: "Allow NULL")
        case .defaultValue: String(localized: "Default")
        case .onUpdate: String(localized: "On Update")
        case .primaryKey: String(localized: "Primary Key")
        case .autoIncrement: String(localized: "Auto Increment")
        case .comment: String(localized: "Comment")
        case .charset: String(localized: "Charset")
        case .collation: String(localized: "Collation")
        case .generated: String(localized: "Generated")
        case .generationExpression: String(localized: "Expression")
        }
    }
}

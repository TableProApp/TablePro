import Foundation

// What an operator menu says, in one wording for both apps. Each app stores its own operators and maps them to these.
// Words lead, so a reader who knows no SQL can pick one; the SQL stands in brackets where the word alone is not enough.
public enum FilterOperatorTitle: CaseIterable, Hashable, Sendable {
    case equal
    case notEqual
    case contains
    case notContains
    case startsWith
    case endsWith
    case greaterThan
    case greaterOrEqual
    case lessThan
    case lessOrEqual
    case isNull
    case isNotNull
    case isEmpty
    case isNotEmpty
    case inList
    case notInList
    case between
    case regex
    case like
    case notLike

    public var text: String {
        switch self {
        case .equal: String(localized: "equals")
        case .notEqual: String(localized: "does not equal")
        case .contains: String(localized: "contains")
        case .notContains: String(localized: "does not contain")
        case .startsWith: String(localized: "starts with")
        case .endsWith: String(localized: "ends with")
        case .greaterThan: String(localized: "greater than")
        case .greaterOrEqual: String(localized: "greater or equal")
        case .lessThan: String(localized: "less than")
        case .lessOrEqual: String(localized: "less or equal")
        case .isNull: String(localized: "has no value (NULL)")
        case .isNotNull: String(localized: "has a value")
        case .isEmpty: String(localized: "is empty")
        case .isNotEmpty: String(localized: "is not empty")
        case .inList: String(localized: "in list")
        case .notInList: String(localized: "not in list")
        case .between: String(localized: "between")
        case .regex: String(localized: "matches pattern (regex)")
        case .like: String(localized: "matches pattern (LIKE)")
        case .notLike: String(localized: "does not match pattern (LIKE)")
        }
    }
}

import Foundation
import TableProSQLGrammar

// The type as `DBMS_METADATA.GET_DDL` writes it, from the `ALL_TAB_COLUMNS` fields DM 8.1 fills (measured).
public enum DamengColumnType {
    private static let characterTypes: Set<String> = [
        "CHAR", "CHARACTER", "VARCHAR", "VARCHAR2", "NCHAR", "NVARCHAR", "NVARCHAR2"
    ]
    private static let binaryTypes: Set<String> = ["BINARY", "VARBINARY", "RAW"]
    private static let exactNumericTypes: Set<String> = ["NUMBER", "NUMERIC", "DEC", "DECIMAL"]
    private static let datetimeTypes: Set<String> = ["TIME", "TIMESTAMP", "DATETIME"]
    // `CHAR_USED` is always 'B'; a length declared in characters shows as DATA_SCALE 7 instead.
    private static let characterSemanticsScale = 7
    // `TIMESTAMP WITH LOCAL TIME ZONE` stores its precision plus this flag in DATA_SCALE.
    private static let localTimeZoneFlag = 4_096

    public static func spelling(
        dataType: String,
        dataLength: Int?,
        precision: Int?,
        scale: Int?,
        charLength: Int?
    ) -> String {
        let declared = dataType.trimmingCharacters(in: .whitespaces)
        let name = declared.uppercased()
        if characterTypes.contains(name) {
            guard let length = charLength ?? dataLength, length > 0 else { return name }
            return scale == characterSemanticsScale ? "\(name)(\(length) CHAR)" : "\(name)(\(length))"
        }
        if binaryTypes.contains(name) {
            guard let length = dataLength, length > 0 else { return name }
            return "\(name)(\(length))"
        }
        if exactNumericTypes.contains(name) {
            guard let precision, precision > 0 else { return name }
            return "\(name)(\(precision),\(scale ?? 0))"
        }
        if datetimeTypes.contains(name) {
            guard let fraction = fractionalPrecision(scale) else { return name }
            return "\(name)(\(fraction))"
        }
        if name.hasSuffix(" TIME ZONE"), let space = name.firstIndex(of: " ") {
            guard let fraction = fractionalPrecision(scale) else { return name }
            return "\(name[..<space])(\(fraction))\(name[space...])"
        }
        if name.hasPrefix("INTERVAL ") {
            return interval(name, leading: precision, fraction: scale)
        }
        return declared
    }

    private static func fractionalPrecision(_ scale: Int?) -> Int? {
        guard let scale, scale >= 0 else { return nil }
        return scale >= localTimeZoneFlag ? scale - localTimeZoneFlag : scale
    }

    // DATA_PRECISION is the leading field's precision and DATA_SCALE the seconds' fraction, written only on SECOND.
    private static func interval(_ name: String, leading: Int?, fraction: Int?) -> String {
        let units = name.dropFirst("INTERVAL ".count).components(separatedBy: " TO ")
        guard let first = units.first, !first.isEmpty, units.count <= 2 else { return name }
        let lead = leading.map { "(\($0))" } ?? ""
        guard units.count == 2 else {
            if first == "SECOND", let leading, let fraction {
                return "INTERVAL SECOND(\(leading), \(fraction))"
            }
            return "INTERVAL \(first)\(lead)"
        }
        let last = units[1]
        let tail = last == "SECOND" ? "SECOND" + (fraction.map { "(\($0))" } ?? "") : last
        return "INTERVAL \(first)\(lead) TO \(tail)"
    }
}

public struct DamengIdentity: Sendable, Equatable {
    public let seed: String
    public let increment: String

    public init(seed: String, increment: String) {
        self.seed = seed
        self.increment = increment
    }
}

public struct DamengTableColumn: Sendable, Equatable {
    public let name: String
    public let type: String
    public let defaultValue: String?
    public let isNullable: Bool
    public let identity: DamengIdentity?

    public init(name: String, type: String, defaultValue: String?, isNullable: Bool, identity: DamengIdentity?) {
        self.name = name
        self.type = type
        self.defaultValue = defaultValue
        self.isNullable = isNullable
        self.identity = identity
    }
}

// A PRIMARY KEY, UNIQUE or CHECK constraint as `CREATE TABLE` writes it after the columns. NOT NULL is no check on DM.
public struct DamengTableConstraint: Sendable, Equatable {
    public enum Kind: Sendable, Equatable {
        case primaryKey
        case unique
        case check

        init?(code: String?) {
            switch code?.uppercased() {
            case "P"?: self = .primaryKey
            case "U"?: self = .unique
            case "C"?: self = .check
            default: return nil
            }
        }

        var rank: Int {
            switch self {
            case .primaryKey: return 0
            case .unique: return 1
            case .check: return 2
            }
        }
    }

    public let name: String
    public let kind: Kind
    // In key order for a key; for a check, the columns its condition names.
    public let columns: [String]
    public let condition: String?
    public let isEnabled: Bool
    public let isValidated: Bool
    // A key whose index is the table's clustered index.
    public let isClustered: Bool

    public init(
        name: String,
        kind: Kind,
        columns: [String],
        condition: String? = nil,
        isEnabled: Bool = true,
        isValidated: Bool = true,
        isClustered: Bool = false
    ) {
        self.name = name
        self.kind = kind
        self.columns = columns
        self.condition = condition
        self.isEnabled = isEnabled
        self.isValidated = isValidated
        self.isClustered = isClustered
    }

    // DM names an unnamed constraint CONS<object id>, which another database may already use.
    public var hasGeneratedName: Bool {
        guard name.hasPrefix("CONS") else { return false }
        let digits = name.dropFirst(4)
        return !digits.isEmpty && digits.allSatisfy(\.isASCII) && digits.allSatisfy(\.isNumber)
    }

    public var trimmedCondition: String {
        (condition ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
    }

    // A key states CLUSTER or NOT CLUSTER, so the server's PK_WITH_CLUSTER setting cannot change which one it gets.
    public func clause(quote: (String) -> String) -> String {
        var parts: [String] = []
        if !hasGeneratedName {
            parts.append("CONSTRAINT \(quote(name))")
        }
        let columnList = columns.map(quote).joined(separator: ", ")
        switch kind {
        case .primaryKey:
            parts.append("\(isClustered ? "CLUSTER" : "NOT CLUSTER") PRIMARY KEY (\(columnList))")
        case .unique:
            parts.append("UNIQUE (\(columnList))")
        case .check:
            parts.append("CHECK (\(trimmedCondition))")
        }
        if !isEnabled {
            parts.append("DISABLE")
        }
        return parts.joined(separator: " ")
    }
}

public enum DamengTableDDLError: Error, Equatable, Sendable {
    case noColumns
    case unwritableType(column: String)
    case unwritableDefault(column: String)
    case unwritableCheck(constraint: String)
    case unwritableIndex(name: String)
}

public enum DamengTableDDL {
    public static let databaseTypeId = "Dameng"

    // Catalog text goes in only as one expression or one type, so it cannot end the clause it lands in.
    public static func createTable(
        qualifiedTable: String,
        columns: [DamengTableColumn],
        constraints: [DamengTableConstraint],
        quote: (String) -> String
    ) throws -> String {
        guard !columns.isEmpty else { throw DamengTableDDLError.noColumns }
        var lines = try columns.map { try columnDefinition($0, quote: quote) }
        for constraint in constraints {
            if constraint.kind == .check {
                guard SQLExpressionFragment.isSingleExpression(constraint.trimmedCondition, databaseTypeId: databaseTypeId)
                else { throw DamengTableDDLError.unwritableCheck(constraint: constraint.name) }
            }
            lines.append(constraint.clause(quote: quote))
        }
        return "CREATE TABLE \(qualifiedTable) (\n" + lines.map { "    \($0)" }.joined(separator: ",\n") + "\n);"
    }

    public static func columnDefinition(_ column: DamengTableColumn, quote: (String) -> String) throws -> String {
        guard SQLExpressionFragment.isSingleType(column.type, databaseTypeId: databaseTypeId) else {
            throw DamengTableDDLError.unwritableType(column: column.name)
        }
        var parts = [quote(column.name), column.type]
        if let identity = column.identity {
            parts.append("IDENTITY(\(identity.seed), \(identity.increment))")
        } else if let stored = column.defaultValue {
            let value = SQLExpressionFragment.strippingComments(stored, databaseTypeId: databaseTypeId)
                .trimmingCharacters(in: .whitespacesAndNewlines)
            guard !value.isEmpty, SQLExpressionFragment.isSingleExpression(value, databaseTypeId: databaseTypeId) else {
                throw DamengTableDDLError.unwritableDefault(column: column.name)
            }
            parts.append("DEFAULT \(value)")
        }
        if !column.isNullable {
            parts.append("NOT NULL")
        }
        return parts.joined(separator: " ")
    }

    // Keys first, then checks, each in the order the rows name them. Rows are CONSTRAINT_NAME, CONSTRAINT_TYPE,
    // STATUS, VALIDATED, SEARCH_CONDITION, COLUMN_NAME and the INDEX_TYPE of the constraint's index.
    public static func constraints(from rows: [[String?]]) -> [DamengTableConstraint] {
        var order: [String] = []
        var first: [String: [String?]] = [:]
        var columns: [String: [String]] = [:]
        for row in rows {
            guard let name = row.catalogText(at: 0), DamengTableConstraint.Kind(code: row.catalogText(at: 1)) != nil else {
                continue
            }
            if first[name] == nil {
                order.append(name)
                first[name] = row
                columns[name] = []
            }
            if let column = row.catalogText(at: 5), columns[name]?.contains(column) == false {
                columns[name]?.append(column)
            }
        }
        let parsed = order.enumerated().compactMap { offset, name -> (Int, DamengTableConstraint)? in
            guard let row = first[name], let kind = DamengTableConstraint.Kind(code: row.catalogText(at: 1)) else {
                return nil
            }
            return (offset, DamengTableConstraint(
                name: name,
                kind: kind,
                columns: columns[name] ?? [],
                condition: kind == .check ? row.catalogText(at: 4) : nil,
                isEnabled: row.catalogText(at: 2)?.uppercased() != "DISABLED",
                isValidated: row.catalogText(at: 3)?.uppercased() != "NOT VALIDATED",
                isClustered: row.catalogText(at: 6)?.uppercased() == "CLUSTER"
            ))
        }
        return parsed
            .sorted { ($0.1.kind.rank, $0.0) < ($1.1.kind.rank, $1.0) }
            .map(\.1)
    }

    public static func commentOnRelation(
        qualifiedName: String,
        isView: Bool,
        comment: String,
        literal: (String) -> String
    ) -> String {
        "COMMENT ON \(isView ? "VIEW" : "TABLE") \(qualifiedName) IS \(literal(comment))"
    }

    public static func commentOnColumn(
        qualifiedTable: String,
        column: String,
        comment: String,
        quote: (String) -> String,
        literal: (String) -> String
    ) -> String {
        "COMMENT ON COLUMN \(qualifiedTable).\(quote(column)) IS \(literal(comment))"
    }

    // ALL_VIEWS.TEXT is the query alone, with names it normalized, for a server without DBMS_METADATA.
    // The column list keeps names a `CREATE VIEW V (A, B)` gave, which the query's own text does not carry.
    public static func createView(
        qualifiedView: String,
        columns: [String],
        query: String,
        quote: (String) -> String
    ) -> String {
        let list = columns.isEmpty ? "" : " (\(columns.map(quote).joined(separator: ", ")))"
        return "CREATE OR REPLACE VIEW \(qualifiedView)\(list) AS\n\(query.trimmingCharacters(in: .whitespacesAndNewlines))"
    }
}

extension Array where Element == String? {
    func catalogText(at index: Int) -> String? {
        guard indices.contains(index), let value = self[index] else { return nil }
        return value
    }
}

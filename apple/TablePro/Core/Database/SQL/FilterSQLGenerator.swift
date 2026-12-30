//
//  FilterSQLGenerator.swift
//  TablePro
//
//  Generates SQL WHERE clauses from filter definitions
//

import Foundation
import TableProPluginKit
import TableProSQLGrammar
import TableProSQLQuoting

/// Generates SQL WHERE clauses from filter definitions
struct FilterSQLGenerator {
    private enum RenderedLiteral {
        case null
        case value(String)

        var sqlText: String {
            switch self {
            case .null:
                return "NULL"
            case .value(let text):
                return text
            }
        }
    }

    private let dialect: SQLDialectDescriptor
    private let quoteIdentifierFn: (String) -> String
    private let columnTypesByName: [String: ColumnType]
    private let stringLiteralPrefix: String
    /// The engine's type family, for the comparisons a dialect descriptor cannot describe.
    private let family: SQLTypeFamily?
    // Oracle reads the literal '' as NULL, and so does KingbaseES in Oracle mode, which its type cannot tell apart
    // from its PostgreSQL mode, so `c != ''` matches no row there.
    private let readsEmptyStringAsNull: Bool
    private let stringEscapes: SQLStringEscapes
    private let databaseType: DatabaseType?
    private let regexFilters: RegexFilterSyntax
    private let castsJSON: Bool
    private let widensFloats: Bool

    init(
        dialect: SQLDialectDescriptor,
        columns: [String] = [],
        columnTypes: [ColumnType] = [],
        quoteIdentifier: ((String) -> String)? = nil,
        stringLiteralPrefix: String = "",
        databaseType: DatabaseType? = nil,
        stringEscapes: SQLStringEscapes? = nil,
        server: PluginServerIdentity? = nil
    ) {
        self.dialect = dialect
        self.databaseType = databaseType
        self.widensFloats = databaseType.map { MySQLServerValues.sendsWholeFloats($0, server: server) } ?? false
        self.castsJSON = databaseType.map { MySQLServerValues.comparesJSONByValue($0, server: server) } ?? false
        self.regexFilters = databaseType
            .flatMap { PluginMetadataRegistry.shared.snapshot(for: $0) }?.capabilities.regexFilters ?? .dialect
        self.quoteIdentifierFn = quoteIdentifier ?? quoteIdentifierFromDialect(dialect, databaseType: databaseType)
        self.columnTypesByName = ColumnTypeSQLQuoting.lookupByName(columns: columns, columnTypes: columnTypes)
        self.stringLiteralPrefix = stringLiteralPrefix
        self.family = databaseType.map(SQLTypeFamily.of)
        self.readsEmptyStringAsNull = family == .oracle || databaseType == .kingbasees
        // Without the session's escapes the descriptor answers. Snowflake takes `ESCAPE '!'` yet reads `\'` as a
        // quote; BigQuery and Spanner read `\` without declaring it.
        self.stringEscapes = stringEscapes ?? (databaseType == .mssql ? .sqlServer : SQLStringEscapes(
            backslashEscapes: dialect.requiresBackslashEscaping || dialect.likeEscapeStyle == .implicit
        ))
    }

    /// The one place a string literal is spelled, so the engine's prefix cannot be forgotten on
    /// one arm and applied on another.
    private func quotedLiteral(_ escapedBody: String) -> String {
        "\(stringLiteralPrefix)'\(escapedBody)'"
    }

    // MARK: - Public API

    /// The WHERE clause, empty when no complete filter is given, or nil when a complete filter
    /// cannot be written for this engine. Leaving that one out would run the query without it,
    /// and every row would come back under a panel that says it is filtered.
    func generateWhereClause(from filters: [TableFilter], logicMode: FilterLogicMode = .and) -> String? {
        var conditions: [String] = []
        for filter in filters where filter.isValid {
            guard let condition = generateCondition(from: filter) else { return nil }
            conditions.append(condition)
        }
        guard !conditions.isEmpty else { return "" }
        let separator = logicMode == .and ? " AND " : " OR "
        return "WHERE " + conditions.joined(separator: separator)
    }

    /// Whether a complete raw condition could leave the parentheses it runs in: a comment, a second
    /// statement, or a quote or parenthesis it does not close, so `1=1); DELETE …` is refused. It is
    /// read every way the engine may lex it. T-SQL's rule that only one parenthesised group is one
    /// expression is left out, because those parentheses are that group. A driver that writes its own
    /// SQL takes the condition as given, so every path that hands one to a driver asks this first.
    static func refusesRawCondition(_ filter: TableFilter, databaseType: DatabaseType?) -> Bool {
        guard filter.isValid, filter.isRawSQL else { return false }
        let readings = (databaseType?.lexicalReadings.all ?? SQLLexicalProfile.everyKnownReading)
            .map { $0.subtracting(.unterminatedStatements) }
        return !SQLExpressionFragment.isSingleExpression(filter.value, readings: readings)
    }

    /// Whether a complete regex runs on an engine with no regex of its own. Written as a `LIKE` it would match other
    /// rows than the pattern names, so it is refused before a driver that would do that is asked.
    static func refusesRegex(_ filter: TableFilter, databaseType: DatabaseType?) -> Bool {
        guard filter.isValid, !filter.isRawSQL, filter.filterOperator == .regex, let databaseType else { return false }
        return PluginMetadataRegistry.shared.snapshot(for: databaseType)?.supportsRegexFilters == false
    }

    static func refuses(_ filter: TableFilter, databaseType: DatabaseType?) -> Bool {
        refusesRawCondition(filter, databaseType: databaseType) || refusesRegex(filter, databaseType: databaseType)
    }

    /// Whether a count may not hand these filters to a driver: a condition the page would refuse,
    /// or a comparison on a column named like the raw row, which a driver would read as a raw condition.
    static func withholdsFromDriver(_ filters: [TableFilter], databaseType: DatabaseType) -> Bool {
        let speaksSQL = PluginMetadataRegistry.shared.snapshot(for: databaseType)?.editor.sqlDialect != nil
        return filters.contains { filter in
            guard filter.isEnabled else { return false }
            if filter.namesRawConditionColumn { return true }
            return speaksSQL && refuses(filter, databaseType: databaseType)
        }
    }

    /// What the reader is told when a condition is refused, or nil when none is.
    static func refusalMessage(for filters: [TableFilter], databaseType: DatabaseType?) -> String? {
        if filters.contains(where: { refusesRawCondition($0, databaseType: databaseType) }) {
            return String(localized: "A raw SQL filter must be one condition: no comment, no second statement, and every quote and parenthesis closed.")
        }
        guard let databaseType, filters.contains(where: { refusesRegex($0, databaseType: databaseType) }) else { return nil }
        return String(
            format: String(localized: "%@ can't match a pattern (regex). Choose another operator, such as contains."),
            databaseType.displayName
        )
    }

    /// Generate just the conditions (without WHERE keyword)
    func generateConditions(from filters: [TableFilter], logicMode: FilterLogicMode = .and) -> String {
        let conditions = filters.compactMap { generateCondition(from: $0) }
        let separator = logicMode == .and ? " AND " : " OR "
        return conditions.joined(separator: separator)
    }

    func generateCondition(from filter: TableFilter) -> String? {
        guard filter.isValid else { return nil }

        if filter.isRawSQL {
            guard !Self.refusesRawCondition(filter, databaseType: databaseType) else { return nil }
            return "(\(filter.value))"
        }

        let quotedColumn = quoteIdentifierFn(filter.columnName)
        let columnType = columnTypesByName[filter.columnName]
        let folding = caseFolding(for: filter, columnType: columnType)

        switch filter.filterOperator {
        case .equal, .notEqual:
            let negated = filter.filterOperator == .notEqual
            if let match = eitherStorageComparison(quotedColumn, filter.value, columnType: columnType, negated: negated) {
                return match
            }
            switch renderLiteral(filter.value, columnType: columnType) {
            case .null:
                return "\(quotedColumn) \(negated ? "IS NOT NULL" : "IS NULL")"
            case .value(let literal):
                return generateComparisonCondition(
                    column: quotedColumn, columnType: columnType, literal: literal,
                    rawValue: filter.value, negated: negated, folding: folding
                )
            }

        case .contains, .notContains, .startsWith, .endsWith:
            return generateLikeFamilyCondition(
                column: patternOperand(quotedColumn, columnType: columnType), filter: filter, folding: folding
            )

        case .greaterThan:
            return "\(quotedColumn) > \(renderLiteral(filter.value, columnType: columnType).sqlText)"

        case .greaterOrEqual:
            return "\(quotedColumn) >= \(renderLiteral(filter.value, columnType: columnType).sqlText)"

        case .lessThan:
            return "\(quotedColumn) < \(renderLiteral(filter.value, columnType: columnType).sqlText)"

        case .lessOrEqual:
            return "\(quotedColumn) <= \(renderLiteral(filter.value, columnType: columnType).sqlText)"

        case .isNull:
            return "\(quotedColumn) IS NULL"

        case .isNotNull:
            return "\(quotedColumn) IS NOT NULL"

        case .isEmpty:
            guard ColumnTypeSQLQuoting.supportsEmptyStringComparison(columnType) else {
                return "\(quotedColumn) IS NULL"
            }
            let operand = patternOperand(quotedColumn, columnType: columnType)
            return "(\(quotedColumn) IS NULL OR \(emptyValueTest(operand, negated: false)))"

        case .isNotEmpty:
            guard ColumnTypeSQLQuoting.supportsEmptyStringComparison(columnType) else {
                return "\(quotedColumn) IS NOT NULL"
            }
            let operand = patternOperand(quotedColumn, columnType: columnType)
            return "(\(quotedColumn) IS NOT NULL AND \(emptyValueTest(operand, negated: true)))"

        case .inList:
            return generateInCondition(
                column: quotedColumn, values: filter.value, columnType: columnType,
                negated: false, folding: folding
            )

        case .notInList:
            return generateInCondition(
                column: quotedColumn, values: filter.value, columnType: columnType,
                negated: true, folding: folding
            )

        case .between:
            guard let secondValue = filter.secondValue, !secondValue.isEmpty else { return nil }
            let lower = renderLiteral(filter.value, columnType: columnType).sqlText
            let upper = renderLiteral(secondValue, columnType: columnType).sqlText
            // MySQL's BETWEEN reads both ends of a JSON range as strings.
            if comparesJSONByValue(columnType) { return "(\(quotedColumn) >= \(lower) AND \(quotedColumn) <= \(upper))" }
            return "\(quotedColumn) BETWEEN \(lower) AND \(upper)"

        case .regex:
            let operand = patternOperand(quotedColumn, columnType: columnType)
            return generateRegexCondition(
                column: operand, pattern: filter.value,
                ignoresCase: !filter.isCaseSensitive || showsOracleRegion(columnType)
            )
        }
    }

    private func emptyValueTest(_ operand: String, negated: Bool) -> String {
        guard readsEmptyStringAsNull else { return "\(operand) \(negated ? "!=" : "=") ''" }
        return "LENGTH(\(operand)) \(negated ? ">" : "=") 0"
    }

    /// SQLite keeps integer 5 and text '5' apart in a column with no affinity, and the grid reads both as `5`,
    /// so SQLite's own text for a number matches either one.
    private func eitherStorageComparison(_ column: String, _ value: String, columnType: ColumnType?, negated: Bool) -> String? {
        let trimmed = value.trimmingCharacters(in: .whitespaces)
        guard comparesEitherStorageClass(columnType), SQLiteNumberText.isStoredSpelling(trimmed) else { return nil }
        return eitherStorageMatch(column, literals: [trimmed, quotedLiteral(trimmed)], texts: [quotedLiteral(trimmed)], negated: negated)
    }

    /// IN keeps the index; CAST holds the match to the text SQLite reads the value back as, which the grid showed,
    /// so a REAL that another spelling of the same number parses to is not matched as well.
    private func eitherStorageMatch(_ column: String, literals: [String], texts: [String], negated: Bool) -> String {
        let read = texts.count == 1 ? "= \(texts[0])" : "IN (\(texts.joined(separator: ", ")))"
        let match = "\(column) IN (\(literals.joined(separator: ", "))) AND CAST(\(column) AS TEXT) \(read)"
        return negated ? "NOT (\(match))" : "(\(match))"
    }

    private func comparesEitherStorageClass(_ columnType: ColumnType?) -> Bool {
        guard family == .sqlite else { return false }
        switch columnType {
        case nil, .blob?:
            return true
        case .text(let rawType)?:
            let declared = (rawType ?? "").trimmingCharacters(in: .whitespaces).uppercased()
            return declared.isEmpty || declared == "ANY"
        default:
            return false
        }
    }

    /// The operand `LIKE`, a regex and a case fold see. An engine that names a
    /// `textCastTypeName` refuses those on anything but character data, so every other column
    /// is cast first, including one whose type the grid has not resolved yet, because a cast
    /// to text is valid on every column and a bare operand is not. A plain `=` keeps the
    /// column's own type and its index.
    private func patternOperand(_ column: String, columnType: ColumnType?) -> String {
        if let shown = oracleTemporalText(column, columnType: columnType) { return shown }
        guard let castType = dialect.textCastTypeName,
              !ColumnTypeSQLQuoting.isCharacterType(columnType) else { return column }
        return "CAST(\(column) AS \(castType))"
    }

    private func oracleTemporalText(_ column: String, columnType: ColumnType?) -> String? {
        Self.oracleTemporalText(column, columnType: columnType, databaseType: databaseType)
    }

    private func showsOracleRegion(_ columnType: ColumnType?) -> Bool {
        guard databaseType == .oracle, let typeName = columnType?.rawType else { return false }
        return OracleTemporalText.ignoresCase(typeName: typeName)
    }

    // Oracle alone: its type family also holds engines that show a date another way.
    static func oracleTemporalText(_ column: String, columnType: ColumnType?, databaseType: DatabaseType?) -> String? {
        guard databaseType == .oracle, let columnType, columnType.isDateType, let typeName = columnType.rawType else { return nil }
        return OracleTemporalText.expression(column, typeName: typeName)
    }

    // MARK: - Case Sensitivity

    private func caseFolding(for filter: TableFilter, columnType: ColumnType?) -> PluginSQLCaseFolding {
        let compares = Self.comparisonOperators.contains(filter.filterOperator)
        // A date matched as text can hold a region's name.
        let matchesDateText = !compares && oracleTemporalText("", columnType: columnType) != nil
        let matchesCase = filter.isCaseSensitive && !(matchesDateText && showsOracleRegion(columnType))
            || !filter.filterOperator.supportsCaseSensitivity
            || !(allowsCaseFolding(columnType) || matchesDateText)
            || compares && hasNoCase(columnType)
        return PluginSQLCaseFolding.resolve(
            style: dialect.caseSensitivityStyle,
            foldFunction: dialect.caseFoldFunction,
            isCaseSensitive: matchesCase
        )
    }

    /// Folding a non-text column is a type error on strict engines, so only fold
    /// columns that are text or whose type the grid has not resolved, unless the
    /// dialect casts the operand to text first, which makes every column foldable.
    private func allowsCaseFolding(_ columnType: ColumnType?) -> Bool {
        columnType == nil
            || ColumnTypeSQLQuoting.isKnownTextLike(columnType)
            || dialect.textCastTypeName != nil
    }

    /// A number or a boolean has no case, and compared folded as text `5.50` would no longer equal `5.5`.
    /// A pattern still folds: `contains TRUE` finds PostgreSQL's `true`.
    private func hasNoCase(_ columnType: ColumnType?) -> Bool {
        switch columnType {
        case .integer?, .decimal?, .boolean?:
            return true
        default:
            return false
        }
    }

    private static let comparisonOperators: Set<FilterOperator> = [.equal, .notEqual, .inList, .notInList]

    private func foldedComparison(_ literal: String, folding: PluginSQLCaseFolding) -> String? {
        guard folding.foldsComparisonOperands else { return literal }
        guard literal.unicodeScalars.first == "'" else { return nil }
        return folding.fold(literal)
    }

    // MARK: - IN Conditions

    /// Generate IN/NOT IN with proper NULL handling.
    /// SQL `IN (NULL)` never matches — extract NULLs into a separate IS NULL / IS NOT NULL clause.
    private func generateInCondition(
        column: String,
        values: String,
        columnType: ColumnType?,
        negated: Bool,
        folding: PluginSQLCaseFolding
    ) -> String? {
        let parsed = comparesJSONByValue(columnType)
            ? MySQLJSONLiteral.listItems(values)
            : FilterOperand.listItems(values)
        guard !parsed.isEmpty else { return nil }

        var literals: [String] = []
        var texts: [String] = []
        var hasNull = false
        let eitherStorage = comparesEitherStorageClass(columnType)
        for item in parsed {
            if eitherStorage, SQLiteNumberText.isStoredSpelling(item) {
                literals.append(contentsOf: [item, quotedLiteral(item)])
                texts.append(quotedLiteral(item))
                continue
            }
            switch renderLiteral(item, columnType: columnType) {
            case .null:
                hasNull = true
            case .value(let literal):
                literals.append(literal)
                texts.append(literal)
            }
        }

        let foldsList = folding.foldsComparisonOperands && literals.allSatisfy { $0.unicodeScalars.first == "'" }
        let nonNullValues = foldsList ? literals.map(folding.fold) : literals
        let foldedColumn = foldsList ? folding.fold(patternOperand(column, columnType: columnType)) : column
        let inClause: String? = nonNullValues.isEmpty ? nil : {
            if eitherStorage, literals.count > texts.count {
                return eitherStorageMatch(column, literals: literals, texts: texts, negated: negated)
            }
            let list = nonNullValues.joined(separator: ", ")
            return negated
                ? "\(foldedColumn) NOT IN (\(list))"
                : "\(foldedColumn) IN (\(list))"
        }()

        let nullClause: String? = hasNull ? {
            negated ? "\(column) IS NOT NULL" : "\(column) IS NULL"
        }() : nil

        switch (inClause, nullClause) {
        case let (inC?, nullC?):
            let joiner = negated ? " AND " : " OR "
            return "(\(inC)\(joiner)\(nullC))"
        case let (inC?, nil):
            return inC
        case let (nil, nullC?):
            return nullC
        case (nil, nil):
            return nil
        }
    }

    // MARK: - LIKE Conditions

    // An implicit-style engine escapes LIKE with a backslash by default and takes no clause, unless the session turned
    // backslash escapes off: MySQL's NO_BACKSLASH_ESCAPES leaves LIKE with no escape at all.
    private var likeEscapeClause: String {
        guard dialect.likeEscapeStyle == .implicit else { return " ESCAPE '!'" }
        return stringEscapes.backslashEscapes ? "" : " ESCAPE '\\'"
    }

    private func generateLikeFamilyCondition(
        column: String,
        filter: TableFilter,
        folding: PluginSQLCaseFolding
    ) -> String? {
        let negated = filter.filterOperator == .notContains
        if folding.usesRegexForLike {
            let pattern = PluginSQLRegexPattern.pattern(
                matchingLiteral: filter.value,
                anchoring: regexAnchoring(for: filter.filterOperator),
                ignoresCase: false
            )
            guard let condition = generateRegexCondition(column: column, pattern: pattern, ignoresCase: true) else { return nil }
            return negated ? "NOT (\(condition))" : condition
        }
        let escaped = escapeLikeWildcards(filter.value)
        let pattern: String
        switch filter.filterOperator {
        case .startsWith:
            pattern = "\(escaped)%"
        case .endsWith:
            pattern = "%\(escaped)"
        default:
            pattern = "%\(escaped)%"
        }
        let wildcards = pattern.utf8.count - escaped.utf8.count
        if SQLSubstringMatch.exceeds(escaped, wildcards: wildcards, limit: dialect.likePatternByteLimit) {
            return generateSubstringCondition(column: column, filter: filter)
        }
        return generateLikeCondition(column: column, pattern: pattern, negated: negated, folding: folding)
    }

    /// The engine rejects a LIKE pattern this long, so the value is matched as a plain substring, which needs no
    /// wildcard escape.
    private func generateSubstringCondition(column: String, filter: TableFilter) -> String {
        let literal = quotedLiteral(escapeStringValue(filter.value))
        let fold = dialect.caseFoldFunction
        switch filter.filterOperator {
        case .startsWith:
            return SQLSubstringMatch.startsWith(column, literal: literal, fold: fold)
        case .endsWith:
            return SQLSubstringMatch.endsWith(column, literal: literal, fold: fold)
        case .notContains:
            return SQLSubstringMatch.notContains(column, literal: literal, fold: fold)
        default:
            return SQLSubstringMatch.contains(column, literal: literal, fold: fold)
        }
    }

    private func generateLikeCondition(
        column: String,
        pattern: String,
        negated: Bool,
        folding: PluginSQLCaseFolding
    ) -> String {
        let quotedPattern = quotedLiteral(escapeStringValue(pattern))
        let keyword = negated ? folding.notLikeKeyword : folding.likeKeyword
        let operand = folding.foldingLikeOperand(column)
        return "\(operand) \(keyword) \(folding.foldingLikeOperand(quotedPattern))\(likeEscapeClause)"
    }

    private func generateComparisonCondition(
        column: String,
        columnType: ColumnType?,
        literal: String,
        rawValue: String,
        negated: Bool,
        folding: PluginSQLCaseFolding
    ) -> String? {
        if folding.usesRegexForLike {
            let pattern = PluginSQLRegexPattern.pattern(
                matchingLiteral: rawValue, anchoring: .exact, ignoresCase: false
            )
            guard let condition = generateRegexCondition(
                column: patternOperand(column, columnType: columnType), pattern: pattern, ignoresCase: true
            ) else { return nil }
            return negated ? "NOT (\(condition))" : condition
        }
        let operatorText = negated ? "!=" : "="
        guard let foldedValue = foldedComparison(literal, folding: folding) else {
            return "\(column) \(operatorText) \(literal)"
        }
        let foldedColumn = folding.foldsComparisonOperands
            ? folding.fold(patternOperand(column, columnType: columnType))
            : column
        return "\(foldedColumn) \(operatorText) \(foldedValue)"
    }

    private func regexAnchoring(for filterOperator: FilterOperator) -> PluginSQLRegexPattern.Anchoring {
        switch filterOperator {
        case .startsWith:
            return .prefix
        case .endsWith:
            return .suffix
        default:
            return .unanchored
        }
    }

    // MARK: - REGEX Conditions

    // Nil where nothing here can spell a regex: no other condition matches the same rows.
    private func generateRegexCondition(column: String, pattern: String, ignoresCase: Bool) -> String? {
        let escapedPattern = escapeStringValue(pattern)

        switch dialect.regexSyntax {
        case .regexp:
            guard ignoresCase else { return "\(column) REGEXP '\(escapedPattern)'" }
            return "REGEXP_LIKE(\(column), '\(escapedPattern)', 'i')"
        case .tilde:
            return "\(column) \(ignoresCase ? "~*" : "~") '\(escapedPattern)'"
        case .regexpMatches:
            guard ignoresCase else { return "regexp_matches(\(column), '\(escapedPattern)')" }
            return "regexp_matches(\(column), '\(escapedPattern)', 'i')"
        case .regexpLike:
            guard ignoresCase else { return "REGEXP_LIKE(\(column), '\(escapedPattern)')" }
            // Trino's REGEXP_LIKE takes two arguments and reads case from a flag inside the pattern.
            guard dialect.caseSensitivityStyle != .regexFlag else {
                return "REGEXP_LIKE(\(column), '(?i)\(escapedPattern)')"
            }
            return "REGEXP_LIKE(\(column), '\(escapedPattern)', 'i')"
        case .match:
            guard ignoresCase else { return "match(\(column), '\(escapedPattern)')" }
            return "match(\(column), '(?i)\(escapedPattern)')"
        case .unsupported:
            guard regexFilters == .regexpContains else { return nil }
            return "REGEXP_CONTAINS(CAST(\(column) AS STRING), '\(ignoresCase ? "(?i)" : "")\(escapedPattern)')"
        }
    }

    // MARK: - Value Escaping

    private func renderLiteral(_ value: String, columnType: ColumnType?) -> RenderedLiteral {
        let trimmed = value.trimmingCharacters(in: .whitespaces)
        // Ahead of the NULL keyword: `null` is a JSON value, and not the same as a column that holds NULL.
        if comparesJSONByValue(columnType), MySQLJSONLiteral.isJSON(trimmed) {
            return .value(MySQLJSONLiteral.cast(quotedLiteral(escapeStringValue(trimmed))))
        }
        guard !FilterOperand.readsAsNullLiteral(value, columnType: columnType) else { return .null }

        if let booleanLiteral = booleanLiteral(for: trimmed, columnType: columnType) {
            return .value(booleanLiteral)
        }

        if let compared = comparedFloat(trimmed, columnType: columnType) {
            return .value(quotedLiteral(compared))
        }

        if ColumnTypeSQLQuoting.isNumericLiteral(trimmed, for: columnType) && !quotesNumbers(of: columnType) {
            return .value(trimmed)
        }

        if readsBitAsNumber(columnType) && RowValueCopyFormatter.isIntegerLiteral(trimmed) {
            return .value(trimmed)
        }

        if let temporal = oracleTemporalLiteral(trimmed, columnType: columnType) {
            return .value(temporal)
        }

        return .value(quotedLiteral(escapeStringValue(trimmed)))
    }

    // Only a number spelled as the grid shows a FLOAT: 16777217 is not one, and rounding it would move a range's end.
    private func comparedFloat(_ value: String, columnType: ColumnType?) -> String? {
        guard widensFloats, let type = columnType?.rawType, MySQLServerValues.isFloatWithoutDecimals(type),
              let float = Float(value),
              Double(float.description) == Double(value) || float.magnitude == .greatestFiniteMagnitude
        else { return nil }
        return MySQLServerValues.comparedFloat(value)
    }

    private func comparesJSONByValue(_ columnType: ColumnType?) -> Bool {
        guard castsJSON, case .json? = columnType else { return false }
        return true
    }

    // Oracle reads a quoted date through NLS_DATE_FORMAT, `DD-MON-RR` by default, and rejects
    // `'2024-01-05'` with ORA-01861; its ANSI literals take exactly these shapes, the time with seconds.
    private func oracleTemporalLiteral(_ value: String, columnType: ColumnType?) -> String? {
        guard family == .oracle, let columnType, columnType.isDateType, !columnType.isTimeOnly else { return nil }
        if databaseType == .oracle, let zoned = OracleTemporalText.zonedLiteral(value) { return zoned }
        let characters = Array(value)
        let isDigit: (Int) -> Bool = { characters[$0].isASCII && characters[$0].isNumber }
        guard characters.count >= 10, [0, 1, 2, 3, 5, 6, 8, 9].allSatisfy(isDigit),
              characters[4] == "-", characters[7] == "-" else { return nil }
        if characters.count == 10 { return "DATE '\(value)'" }
        guard characters.count >= 19, characters[10] == " " || characters[10] == "T",
              [11, 12, 14, 15, 17, 18].allSatisfy(isDigit), characters[13] == ":", characters[16] == ":"
        else { return nil }
        let fraction = characters.dropFirst(19)
        if !fraction.isEmpty {
            guard fraction.first == ".", (2...10).contains(fraction.count),
                  (20 ..< characters.count).allSatisfy(isDigit) else { return nil }
        }
        return "TIMESTAMP '\(String(characters[0..<10])) \(String(characters[11...]))'"
    }

    /// PostgreSQL gives a quoted literal the column's own type, and a `real` never equals the numeric `0.1`.
    private func quotesNumbers(of columnType: ColumnType?) -> Bool {
        guard family == .postgres, case .decimal? = columnType else { return false }
        return true
    }

    /// MySQL reads a `BIT` back as the number it holds and finds no row for `bit = '5'`.
    private func readsBitAsNumber(_ columnType: ColumnType?) -> Bool {
        guard let family, family.readsBitsAsDecimal, case .boolean(let rawType)? = columnType, let rawType,
              case .bitString = SQLTypeParser.parse(rawType, family: family).kind
        else { return false }
        return true
    }

    private func booleanLiteral(for value: String, columnType: ColumnType?) -> String? {
        guard let columnType else { return legacyBooleanLiteral(for: value) }
        guard columnType.isBooleanType else { return nil }
        guard let synonym = ColumnTypeSQLQuoting.booleanSynonym(for: value) else { return nil }
        switch synonym {
        case .isTrue:
            return booleanText(isTrue: true)
        case .isFalse:
            return booleanText(isTrue: false)
        @unknown default:
            return nil
        }
    }

    private func legacyBooleanLiteral(for value: String) -> String? {
        if value.caseInsensitiveCompare("TRUE") == .orderedSame { return booleanText(isTrue: true) }
        if value.caseInsensitiveCompare("FALSE") == .orderedSame { return booleanText(isTrue: false) }
        return nil
    }

    private func booleanText(isTrue: Bool) -> String {
        if dialect.booleanLiteralStyle == .truefalse {
            return isTrue ? "TRUE" : "FALSE"
        }
        return isTrue ? "1" : "0"
    }

    private func escapeStringValue(_ value: String) -> String {
        SQLQuoting.stringLiteralBody(value, escapes: stringEscapes)
    }

    // Only the LIKE layer: escapeStringValue then spells the pattern as a literal.
    private func escapeLikeWildcards(_ value: String) -> String {
        // `[` opens a character class in a SQL Server LIKE pattern.
        SQLQuoting.likePattern(
            value,
            escape: dialect.likeEscapeStyle == .implicit ? "\\" : "!",
            metacharacters: family == .mssql ? ["%", "_", "["] : ["%", "_"]
        )
    }
}

// MARK: - Preview/Display Helpers

extension FilterSQLGenerator {
    /// Generate a preview-friendly query string (for display, not execution), nil when a complete
    /// filter cannot be written for this engine.
    func generatePreviewSQL(
        tableName: String,
        schemaName: String? = nil,
        implicitSchemaName: String? = nil,
        filters: [TableFilter],
        logicMode: FilterLogicMode = .and,
        limit: Int = 1_000,
        pluginDriver: (any PluginDatabaseDriver)? = nil
    ) -> String? {
        // Use plugin dispatch for NoSQL drivers (MongoDB, Redis, etc.)
        if let pluginDriver {
            let queryFilters = filters
                .filter { $0.isEnabled && !$0.columnName.isEmpty }
                .map(\.asPluginQueryFilter)
            if let result = pluginDriver.buildFilteredQuery(
                table: tableName, schema: schemaName, queryFilters: queryFilters,
                logicMode: logicMode == .and ? "and" : "or",
                sortColumns: [], columns: [],
                limit: limit, offset: 0,
                columnKinds: columnTypesByName.mapValues(\.pluginColumnKind)
            ) {
                return result
            }
        }

        let quotedTable = SchemaQualifiedName.render(
            name: tableName, schema: schemaName, implicitSchemaName: implicitSchemaName, quote: quoteIdentifierFn
        )
        var sql = "SELECT * FROM \(quotedTable)"

        guard let whereClause = generateWhereClause(from: filters, logicMode: logicMode) else { return nil }
        if !whereClause.isEmpty {
            sql += "\n\(whereClause)"
        }

        if dialect.paginationStyle == .offsetFetch {
            let orderBy = dialect.offsetFetchOrderBy
            let orderByPrefix = orderBy.isEmpty ? "" : "\(orderBy) "
            sql += "\n\(orderByPrefix)OFFSET 0 ROWS FETCH NEXT \(limit) ROWS ONLY"
        } else {
            sql += "\nLIMIT \(limit)"
        }
        return sql
    }
}

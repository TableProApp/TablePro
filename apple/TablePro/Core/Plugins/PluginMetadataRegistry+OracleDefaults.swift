import Foundation
import TableProPluginKit
import TableProSQLVocabulary

extension PluginMetadataRegistry {
    static let oracleDialect = SQLDialectDescriptor(
        identifierQuote: "\"",
        keywords: [
            "SELECT", "FROM", "WHERE", "JOIN", "INNER", "LEFT", "RIGHT", "OUTER", "CROSS", "FULL",
            "ON", "USING", "AND", "OR", "NOT", "IN", "LIKE", "BETWEEN", "AS",
            "ORDER", "BY", "GROUP", "HAVING", "FETCH", "FIRST", "ROWS", "ONLY", "OFFSET",
            "INSERT", "INTO", "VALUES", "UPDATE", "SET", "DELETE", "MERGE",
            "CREATE", "ALTER", "DROP", "TABLE", "INDEX", "VIEW", "DATABASE", "SCHEMA",
            "PRIMARY", "KEY", "FOREIGN", "REFERENCES", "UNIQUE", "CONSTRAINT",
            "ADD", "MODIFY", "COLUMN", "RENAME",
            "NULL", "IS", "ASC", "DESC", "DISTINCT", "ALL", "ANY", "SOME",
            "SEQUENCE", "SYNONYM", "GRANT", "REVOKE", "TRIGGER", "PROCEDURE",
            "CASE", "WHEN", "THEN", "ELSE", "END", "COALESCE", "NULLIF", "DECODE",
            "UNION", "INTERSECT", "MINUS",
            "DECLARE", "BEGIN", "COMMIT", "ROLLBACK", "SAVEPOINT",
            "EXECUTE", "IMMEDIATE",
            "OVER", "PARTITION", "ROW_NUMBER", "RANK", "DENSE_RANK",
            "RETURNING", "CONNECT", "LEVEL", "START", "WITH", "PRIOR",
            "ROWNUM", "ROWID", "DUAL", "SYSDATE", "SYSTIMESTAMP"
        ],
        functions: SQLEngineVocabulary.oracle.functions,
        dataTypes: SQLEngineVocabulary.oracle.dataTypes,
        tableOptions: SQLEngineVocabulary.oracle.tableOptions,
        regexSyntax: .regexpLike,
        booleanLiteralStyle: .numeric,
        likeEscapeStyle: .explicit,
        paginationStyle: .offsetFetch,
        offsetFetchOrderBy: "",
        autoLimitStyle: .fetchFirst,
        caseSensitivityStyle: .caseFoldFunction,
        operators: SQLEngineVocabulary.oracle.operators.compactMap(SQLOperatorDescriptor.init(vocabulary:)),
        textCastTypeName: nil,
        functionNamesAreCaseInsensitive: SQLEngineVocabulary.oracle.functionNamesAreCaseInsensitive,
        typeNamesAreCaseInsensitive: true
    )

    static let oracleColumnTypes: [String: [String]] = Dictionary(
        uniqueKeysWithValues: SQLEngineVocabulary.oracleDataTypeCategories.map { ($0.name, $0.types) }
    )

    static let oracleConnectionFields: [ConnectionField] = [
        ConnectionField(
            id: OracleConnectionOptions.AdditionalFieldKey.connectionType,
            label: "Connection Type",
            defaultValue: OracleConnectionOptions.IdentifierMode.service.rawValue,
            fieldType: .dropdown(options: [
                .init(value: OracleConnectionOptions.IdentifierMode.service.rawValue, label: "Service Name"),
                .init(value: OracleConnectionOptions.IdentifierMode.sid.rawValue, label: "SID")
            ])
        ),
        ConnectionField(
            id: OracleConnectionOptions.AdditionalFieldKey.serviceName,
            label: "Service Name",
            placeholder: "ORCL",
            visibleWhen: oracleIdentifierRule(.service)
        ),
        ConnectionField(
            id: OracleConnectionOptions.AdditionalFieldKey.sid,
            label: "SID",
            placeholder: "XE",
            visibleWhen: oracleIdentifierRule(.sid)
        ),
        ConnectionField(
            id: OracleConnectionOptions.AdditionalFieldKey.role,
            label: "Role",
            defaultValue: OracleConnectionOptions.Role.normal.rawValue,
            fieldType: .dropdown(options: [
                .init(value: OracleConnectionOptions.Role.normal.rawValue, label: "Normal"),
                .init(value: OracleConnectionOptions.Role.sysdba.rawValue, label: "SYSDBA"),
                .init(value: OracleConnectionOptions.Role.sysoper.rawValue, label: "SYSOPER")
            ])
        ),
        ConnectionField(
            id: OracleConnectionOptions.AdditionalFieldKey.networkEncryption,
            label: "Network Encryption",
            defaultValue: OracleConnectionOptions.NetworkEncryption.accepted.rawValue,
            fieldType: .dropdown(options: [
                .init(value: OracleConnectionOptions.NetworkEncryption.accepted.rawValue, label: "Accepted"),
                .init(value: OracleConnectionOptions.NetworkEncryption.rejected.rawValue, label: "Rejected"),
                .init(value: OracleConnectionOptions.NetworkEncryption.requested.rawValue, label: "Requested"),
                .init(value: OracleConnectionOptions.NetworkEncryption.required.rawValue, label: "Required")
            ])
        )
    ]

    private static func oracleIdentifierRule(_ mode: OracleConnectionOptions.IdentifierMode) -> FieldVisibilityRule {
        FieldVisibilityRule(fieldId: OracleConnectionOptions.AdditionalFieldKey.connectionType, values: [mode.rawValue])
    }
}

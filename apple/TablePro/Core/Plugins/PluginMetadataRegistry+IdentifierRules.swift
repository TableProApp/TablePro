import Foundation
import TableProAutocomplete

// A reserved word, or a name a bare spelling reads as a built-in value, stays quoted even in the folded case.
extension SQLIdentifierRules {
    // PostgreSQL 17 reference, Appendix C: the reserved and "reserved (can be function or type)" key words.
    static let postgreSQL = SQLIdentifierRules(folding: .lower, reservedWords: [
        "ALL", "ANALYSE", "ANALYZE", "AND", "ANY", "ARRAY", "AS", "ASC", "ASYMMETRIC", "BOTH", "CASE", "CAST",
        "CHECK", "COLLATE", "COLUMN", "CONSTRAINT", "CREATE", "CURRENT_CATALOG", "CURRENT_DATE", "CURRENT_ROLE",
        "CURRENT_TIME", "CURRENT_TIMESTAMP", "CURRENT_USER", "DEFAULT", "DEFERRABLE", "DESC", "DISTINCT", "DO",
        "ELSE", "END", "EXCEPT", "FALSE", "FETCH", "FOR", "FOREIGN", "FROM", "GRANT", "GROUP", "HAVING", "IN",
        "INITIALLY", "INTERSECT", "INTO", "LATERAL", "LEADING", "LIMIT", "LOCALTIME", "LOCALTIMESTAMP", "NOT",
        "NULL", "OFFSET", "ON", "ONLY", "OR", "ORDER", "PLACING", "PRIMARY", "REFERENCES", "RETURNING", "SELECT",
        "SESSION_USER", "SOME", "SYMMETRIC", "SYSTEM_USER", "TABLE", "THEN", "TO", "TRAILING", "TRUE", "UNION",
        "UNIQUE", "USER", "USING", "VARIADIC", "WHEN", "WHERE", "WINDOW", "WITH",
        "AUTHORIZATION", "BINARY", "COLLATION", "CONCURRENTLY", "CROSS", "CURRENT_SCHEMA", "FREEZE", "FULL",
        "ILIKE", "INNER", "IS", "ISNULL", "JOIN", "LEFT", "LIKE", "NATURAL", "NOTNULL", "OUTER", "OVERLAPS",
        "RIGHT", "SIMILAR", "TABLESAMPLE", "VERBOSE",
    ])

    // Oracle Database SQL Language Reference: Oracle SQL Reserved Words, then the pseudocolumns and the functions
    // called without parentheses, which a bare column of that name reads as instead.
    static let oracle = SQLIdentifierRules(folding: .upper, reservedWords: [
        "ACCESS", "ADD", "ALL", "ALTER", "AND", "ANY", "AS", "ASC", "AUDIT", "BETWEEN", "BY", "CHAR", "CHECK",
        "CLUSTER", "COLUMN", "COLUMN_VALUE", "COMMENT", "COMPRESS", "CONNECT", "CREATE", "CURRENT", "DATE",
        "DECIMAL", "DEFAULT", "DELETE", "DESC", "DISTINCT", "DROP", "ELSE", "EXCLUSIVE", "EXISTS", "FILE", "FLOAT",
        "FOR", "FROM", "GRANT", "GROUP", "HAVING", "IDENTIFIED", "IMMEDIATE", "IN", "INCREMENT", "INDEX", "INITIAL",
        "INSERT", "INTEGER", "INTERSECT", "INTO", "IS", "LEVEL", "LIKE", "LOCK", "LONG", "MAXEXTENTS", "MINUS",
        "MLSLABEL", "MODE", "MODIFY", "NESTED_TABLE_ID", "NOAUDIT", "NOCOMPRESS", "NOT", "NOWAIT", "NULL", "NUMBER",
        "OF", "OFFLINE", "ON", "ONLINE", "OPTION", "OR", "ORDER", "PCTFREE", "PRIOR", "PUBLIC", "RAW", "RENAME",
        "RESOURCE", "REVOKE", "ROW", "ROWID", "ROWNUM", "ROWS", "SELECT", "SESSION", "SET", "SHARE", "SIZE",
        "SMALLINT", "START", "SUCCESSFUL", "SYNONYM", "SYSDATE", "TABLE", "THEN", "TO", "TRIGGER", "UID", "UNION",
        "UNIQUE", "UPDATE", "USER", "VALIDATE", "VALUES", "VARCHAR", "VARCHAR2", "VIEW", "WHENEVER", "WHERE", "WITH",
        "CONNECT_BY_ISCYCLE", "CONNECT_BY_ISLEAF", "CURRVAL", "NEXTVAL", "OBJECT_ID", "OBJECT_VALUE", "ORA_ROWSCN",
        "XMLDATA", "CURRENT_DATE", "CURRENT_TIMESTAMP", "DBTIMEZONE", "LOCALTIMESTAMP", "SESSIONTIMEZONE",
        "SYSTIMESTAMP",
    ])

    // Snowflake SQL reference, Reserved & limited keywords.
    // DM8 V8 `V$RESERVED_WORDS` where `RES_SQL = 'Y'`, the same on every charset. A column named after a built-in such
    // as `SYSDATE` or `LEVEL` reads as the column, measured, so no pseudocolumn is added.
    static let dameng = SQLIdentifierRules(folding: .upper, reservedWords: [
        "ADD", "ADMIN", "ALL", "ALTER", "AND", "ANY", "ARRAY", "ARRAYLEN", "AS", "ASC", "AUDIT", "AUTO_INCREMENT",
        "BEGIN", "BETWEEN", "BIGDATEDIFF", "BINARY", "BOTH", "BY", "BYTE", "CALL", "CASE", "CAST", "CHAR", "CHECK",
        "CLUSTER", "CLUSTERBTR", "COLLATION", "COLLECT", "COLUMN", "COMMENT", "COMMIT", "CONNECT",
        "CONNECT_BY_ROOT", "CONSTRAINT", "CONTAINS", "CONTEXT", "CONVERT", "CORRESPONDING", "CREATE", "CROSS",
        "CRYPTO", "CUBE", "CURRENT", "CURSOR", "DATEADD", "DATEDIFF", "DATEPART", "DECIMAL", "DECLARE", "DECODE",
        "DEFAULT", "DELETE", "DESC", "DISABLE", "DISKSPACE", "DISTINCT", "DISTRIBUTED", "DOMAIN", "DOUBLE", "DROP",
        "ELSE", "ENABLE", "END", "EQU", "EXCHANGE", "EXEC", "EXECUTE", "EXISTS", "EXTRACT", "FETCH", "FIRST",
        "FLOAT", "FOR", "FOREIGN", "FROM", "FULL", "FULLY", "FUNCTION", "GOTO", "GRANT", "GROUP", "GROUPING",
        "HAVING", "IDENTITY", "IF", "IFNULL", "IMMEDIATE", "IN", "INDEX", "INNER", "INSERT", "INT", "INTERSECT",
        "INTERVAL", "INTO", "IS", "JOIN", "KEEP", "LEADING", "LEFT", "LIKE", "LIST", "LNNVL", "LOGIN", "MINUS",
        "MULTISET", "NATURAL", "NEW", "NEXT", "NOCYCLE", "NOT", "NULL", "OBJECT", "OF", "ON", "OR", "ORDER", "OUT",
        "OVER", "OVERLAY", "PARTITION", "PENDANT", "PERCENT", "PRIMARY", "PRIOR", "PRIVILEGES", "PROCEDURE",
        "PUBLIC", "REF", "REFERENCE", "REFERENCES", "REFERENCING", "REPEAT", "REPLICATE", "RETURN", "RETURNING",
        "REVERSE", "REVOKE", "RIGHT", "ROLLBACK", "ROLLUP", "ROW", "ROWNUM", "ROWS", "SAVEPOINT", "SCHEMA",
        "SECTION", "SELECT", "SET", "SETS", "SIZEOF", "SOME", "STATIC", "SUBPARTITION", "SYNONYM", "TABLE",
        "TIMESTAMPADD", "TIMESTAMPDIFF", "TO", "TOP", "TRAILING", "TRIGGER", "TRIM", "TRUNCATE", "TYPEOF", "UNION",
        "UNIQUE", "UPDATE", "USER", "USING", "VALUES", "VERIFY", "VIEW", "VIRTUAL", "WHEN", "WHENEVER", "WHERE",
        "WITH", "WITHIN", "XMLAGG", "XMLPARSE", "XMLTABLE",
    ])

    static let snowflake = SQLIdentifierRules(folding: .upper, reservedWords: [
        "ACCOUNT", "ALL", "ALTER", "AND", "ANY", "AS", "BETWEEN", "BY", "CASE", "CAST", "CHECK", "COLUMN", "CONNECT",
        "CONNECTION", "CONSTRAINT", "CREATE", "CROSS", "CURRENT", "CURRENT_DATE", "CURRENT_TIME",
        "CURRENT_TIMESTAMP", "CURRENT_USER", "DATABASE", "DELETE", "DISTINCT", "DROP", "ELSE", "EXISTS", "FALSE",
        "FOLLOWING", "FOR", "FROM", "FULL", "GRANT", "GROUP", "GSCLUSTER", "HAVING", "ILIKE", "IN", "INCREMENT",
        "INNER", "INSERT", "INTERSECT", "INTO", "IS", "ISSUE", "JOIN", "LATERAL", "LEFT", "LIKE", "LOCALTIME",
        "LOCALTIMESTAMP", "MINUS", "NATURAL", "NOT", "NULL", "OF", "ON", "OR", "ORDER", "ORGANIZATION", "QUALIFY",
        "REGEXP", "REVOKE", "RIGHT", "RLIKE", "ROW", "ROWS", "SAMPLE", "SCHEMA", "SELECT", "SET", "SOME", "START",
        "TABLE", "TABLESAMPLE", "THEN", "TO", "TRIGGER", "TRUE", "TRY_CAST", "UNION", "UNIQUE", "UPDATE", "USING",
        "VALUES", "VIEW", "WHEN", "WHENEVER", "WHERE", "WITH",
    ])
}

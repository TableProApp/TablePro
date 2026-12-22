import TableProSQLGrammar

// Completion reads an engine's family from the lexical facts only that family's scanner has, as `readsOperatorRuns`
// does, so a registry plugin that declares the same facts completes the same way.
extension SQLLexicalGrammar {
    // `/*! ... */` marks MySQL's scanner, which reads `@` and the run of letters, digits, `.`, `_` and `$` after it as
    // one user variable (sql_lex.cc, MY_LEX_HOSTNAME), so `@u.2` is one name and not a qualified column.
    var readsUserVariables: Bool {
        contains(.executableComments)
    }

    // MySQL reads the word right after a qualifier's dot as a name without a keyword lookup (MY_LEX_IDENT_START), and
    // PostgreSQL's qualified_name takes any ColLabel there, so `app.order` names a table. SQLite refuses `main.order`.
    var takesKeywordAfterQualifier: Bool {
        contains(.executableComments) || contains(.escapeStringPrefix)
    }

    // `$name(...)` marks SQLite's scanner. Its RETURNING reads the changed table by its own name and not by its alias:
    // on SQLite 3.54 `UPDATE orders AS o SET total = 3 RETURNING orders.id` runs and `RETURNING o.id` fails.
    var readsReturningByTableName: Bool {
        contains(.parenthesizedParameterNames)
    }
}

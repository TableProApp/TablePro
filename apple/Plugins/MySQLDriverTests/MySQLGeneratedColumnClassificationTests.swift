//
//  MySQLGeneratedColumnClassificationTests.swift
//  TableProTests
//

import TableProPluginKit
import Testing

struct MySQLGeneratedColumnClassificationTests {
    @Test("STORED GENERATED and VIRTUAL GENERATED are generated", arguments: ["STORED GENERATED", "VIRTUAL GENERATED"])
    func generatedExtras(_ extra: String) {
        #expect(mysqlColumnIsGenerated(extra: extra))
    }

    @Test("Lowercase variants are handled")
    func lowercaseVariants() {
        #expect(mysqlColumnIsGenerated(extra: "stored generated"))
        #expect(mysqlColumnIsGenerated(extra: "virtual generated"))
    }

    @Test("DEFAULT_GENERATED expression defaults are not generated columns")
    func defaultGenerated() {
        #expect(!mysqlColumnIsGenerated(extra: "DEFAULT_GENERATED"))
        #expect(!mysqlColumnIsGenerated(extra: "DEFAULT_GENERATED on update CURRENT_TIMESTAMP"))
    }

    @Test("Other Extra values are not generated columns")
    func otherExtraValues() {
        #expect(!mysqlColumnIsGenerated(extra: "auto_increment"))
        #expect(!mysqlColumnIsGenerated(extra: "on update CURRENT_TIMESTAMP"))
        #expect(!mysqlColumnIsGenerated(extra: ""))
        #expect(!mysqlColumnIsGenerated(extra: nil))
    }

    @Test("An invisible generated column is still generated on MySQL")
    func mysqlInvisibleCombination() {
        #expect(mysqlColumnIsGenerated(extra: "VIRTUAL GENERATED INVISIBLE"))
        #expect(mysqlColumnIsGenerated(extra: "STORED GENERATED INVISIBLE"))
    }

    @Test("MariaDB separates combined attributes with a comma")
    func mariadbInvisibleCombination() {
        #expect(mysqlColumnIsGenerated(extra: "VIRTUAL GENERATED, INVISIBLE"))
        #expect(mysqlColumnIsGenerated(extra: "STORED GENERATED, INVISIBLE"))
    }

    @Test("MariaDB 10.1 and older report a bare marker")
    func mariadbLegacyMarkers() {
        #expect(mysqlColumnIsGenerated(extra: "VIRTUAL"))
        #expect(mysqlColumnIsGenerated(extra: "PERSISTENT"))
        #expect(mysqlColumnIsGenerated(extra: "persistent"))
    }

    @Test("MariaDB values that only look like a bare marker are not generated")
    func mariadbNonGeneratedValues() {
        #expect(!mysqlColumnIsGenerated(extra: "on update current_timestamp()"))
        #expect(!mysqlColumnIsGenerated(extra: "auto_increment, INVISIBLE"))
        #expect(!mysqlColumnIsGenerated(extra: "INVISIBLE"))
        #expect(!mysqlColumnIsGenerated(extra: "WITHOUT SYSTEM VERSIONING"))
    }
}

struct MySQLInvisibleColumnClassificationTests {
    @Test("INVISIBLE is found alone, after MySQL's spaces and after MariaDB's commas", arguments: [
        "INVISIBLE", "invisible", "auto_increment INVISIBLE", "auto_increment, INVISIBLE",
        "VIRTUAL GENERATED INVISIBLE", "STORED GENERATED, INVISIBLE", "DEFAULT_GENERATED INVISIBLE",
    ])
    func invisibleExtras(_ extra: String) {
        #expect(mysqlColumnIsInvisible(extra: extra))
    }

    @Test("Every other Extra value is a column `SELECT *` returns", arguments: [
        nil, "", "auto_increment", "VIRTUAL GENERATED", "on update CURRENT_TIMESTAMP", "NOT_INVISIBLE_AT_ALL",
    ])
    func visibleExtras(_ extra: String?) {
        #expect(!mysqlColumnIsInvisible(extra: extra))
    }
}

struct MySQLIdentityClassificationTests {
    /// MySQL leaves `COLUMN_DEFAULT` null for an AUTO_INCREMENT column, so `Extra` is the only
    /// place the allocation is reported and the app read it as a column with no default.
    @Test("auto_increment reports BY DEFAULT")
    func autoIncrement() {
        #expect(mysqlIdentityKind(extra: "auto_increment") == .byDefault)
        #expect(mysqlIdentityKind(extra: "AUTO_INCREMENT") == .byDefault)
        #expect(mysqlIdentityKind(extra: "auto_increment, INVISIBLE") == .byDefault)
    }

    @Test("Everything else reports no identity")
    func notIdentity() {
        #expect(mysqlIdentityKind(extra: nil) == nil)
        #expect(mysqlIdentityKind(extra: "") == nil)
        #expect(mysqlIdentityKind(extra: "DEFAULT_GENERATED on update CURRENT_TIMESTAMP") == nil)
        #expect(mysqlIdentityKind(extra: "STORED GENERATED") == nil)
    }
}

//
//  MySQLCreateTableTests.swift
//  TableProTests
//
//  Tests for MySQL generateCreateTableSQL implementation.
//

import Foundation
import TableProPluginKit
import Testing

/// The suite used to sit behind `#if canImport(MySQLDriverPlugin)`. The XcodeGen target is named
/// `MySQLDriver`, so no module by that name has ever existed and every case here compiled to
/// nothing. It now runs against the extracted generator, which the test target compiles directly.
struct MySQLCreateTableTests {

    @Test("basic table with single column")
    func basicSingleColumn() {
        let definition = PluginCreateTableDefinition(
            tableName: "users",
            columns: [
                PluginColumnDefinition(name: "id", dataType: "INT", isNullable: false)
            ]
        )

        let sql = mysqlCreateTableSQL(definition: definition, isMariaDB: false)
        #expect(sql != nil)
        #expect(sql!.contains("CREATE TABLE `users`"))
        #expect(sql!.contains("`id` INT NOT NULL"))
    }

    @Test("An invisible column is created invisible, unless the server is too old for it")
    func invisibleColumn() throws {
        var note = PluginColumnDefinition(name: "note", dataType: "TEXT")
        note.isInvisible = true
        let definition = PluginCreateTableDefinition(
            tableName: "t", columns: [PluginColumnDefinition(name: "id", dataType: "INT", isNullable: false), note]
        )
        let current = try #require(mysqlCreateTableSQL(definition: definition, isMariaDB: false))
        let old = try #require(mysqlCreateTableSQL(definition: definition, isMariaDB: false, takesInvisible: false))
        #expect(current.contains("`note` TEXT NULL INVISIBLE"))
        #expect(old.contains("`note` TEXT NULL"))
        #expect(!old.contains("INVISIBLE"))
    }

    @Test("MariaDB gets a required column with no default as a visible one, since it refuses it invisible")
    func requiredInvisibleColumnOnMariaDB() throws {
        var tenant = PluginColumnDefinition(name: "tenant_id", dataType: "INT", isNullable: false)
        tenant.isInvisible = true
        var region = PluginColumnDefinition(name: "region", dataType: "INT", isNullable: false, defaultValue: "1")
        region.isInvisible = true
        let definition = PluginCreateTableDefinition(tableName: "t", columns: [PluginColumnDefinition(name: "id", dataType: "INT"), tenant, region])
        let mariaDB = try #require(mysqlCreateTableSQL(definition: definition, isMariaDB: true))
        #expect(mariaDB.contains("`tenant_id` INT NOT NULL,"))
        #expect(mariaDB.contains("`region` INT NOT NULL DEFAULT 1 INVISIBLE"))
        let mySQL = try #require(mysqlCreateTableSQL(definition: definition, isMariaDB: false))
        #expect(mySQL.contains("`tenant_id` INT NOT NULL INVISIBLE"))
    }

    @Test("A table whose only known columns are invisible is created with them visible")
    func onlyInvisibleColumns() throws {
        var id = PluginColumnDefinition(name: "event_id", dataType: "BIGINT")
        id.isInvisible = true
        let definition = PluginCreateTableDefinition(tableName: "events", columns: [id])
        let sql = try #require(mysqlCreateTableSQL(definition: definition, isMariaDB: false))
        #expect(!sql.contains("INVISIBLE"))
    }

    @Test("empty columns returns nil")
    func emptyColumns() {
        let definition = PluginCreateTableDefinition(tableName: "empty", columns: [])
        #expect(mysqlCreateTableSQL(definition: definition, isMariaDB: false) == nil)
    }

    @Test("auto increment adds PRIMARY KEY")
    func autoIncrementPK() {
        let definition = PluginCreateTableDefinition(
            tableName: "posts",
            columns: [
                PluginColumnDefinition(name: "id", dataType: "BIGINT", isNullable: false, autoIncrement: true),
                PluginColumnDefinition(name: "title", dataType: "VARCHAR(255)", isNullable: false)
            ]
        )

        let sql = mysqlCreateTableSQL(definition: definition, isMariaDB: false)!
        #expect(sql.contains("AUTO_INCREMENT"))
        #expect(sql.contains("PRIMARY KEY (`id`)"))
    }

    @Test("explicit primary key columns")
    func explicitPrimaryKey() {
        let definition = PluginCreateTableDefinition(
            tableName: "composite",
            columns: [
                PluginColumnDefinition(name: "user_id", dataType: "INT", isNullable: false),
                PluginColumnDefinition(name: "role_id", dataType: "INT", isNullable: false)
            ],
            primaryKeyColumns: ["user_id", "role_id"]
        )

        let sql = mysqlCreateTableSQL(definition: definition, isMariaDB: false)!
        #expect(sql.contains("PRIMARY KEY (`user_id`, `role_id`)"))
    }

    @Test("table options: engine, charset, collation")
    func tableOptions() {
        let definition = PluginCreateTableDefinition(
            tableName: "t",
            columns: [PluginColumnDefinition(name: "id", dataType: "INT")],
            engine: "MyISAM",
            charset: "latin1",
            collation: "latin1_swedish_ci"
        )

        let sql = mysqlCreateTableSQL(definition: definition, isMariaDB: false)!
        #expect(sql.contains("ENGINE=MyISAM"))
        #expect(sql.contains("DEFAULT CHARSET=latin1"))
        #expect(sql.contains("COLLATE=latin1_swedish_ci"))
    }

    @Test("A table character set no catalog lists is backticked rather than spliced in")
    func unsafeTableCharsetIsQuoted() {
        let definition = PluginCreateTableDefinition(
            tableName: "t",
            columns: [PluginColumnDefinition(name: "id", dataType: "INT")],
            charset: "latin1 ENGINE=x",
            collation: "latin1_bin"
        )

        let sql = mysqlCreateTableSQL(definition: definition, isMariaDB: false)!
        #expect(sql.contains("DEFAULT CHARSET=`latin1 ENGINE=x` COLLATE=latin1_bin"))
    }

    @Test("IF NOT EXISTS flag")
    func ifNotExists() {
        let definition = PluginCreateTableDefinition(
            tableName: "t",
            columns: [PluginColumnDefinition(name: "id", dataType: "INT")],
            ifNotExists: true
        )

        let sql = mysqlCreateTableSQL(definition: definition, isMariaDB: false)!
        #expect(sql.contains("CREATE TABLE IF NOT EXISTS"))
    }

    @Test("column with UNSIGNED, DEFAULT, COMMENT")
    func fullColumnDefinition() {
        let definition = PluginCreateTableDefinition(
            tableName: "products",
            columns: [
                PluginColumnDefinition(
                    name: "price",
                    dataType: "DECIMAL(10,2)",
                    isNullable: false,
                    defaultValue: "0.00",
                    comment: "Product price",
                    unsigned: true
                )
            ]
        )

        let sql = mysqlCreateTableSQL(definition: definition, isMariaDB: false)!
        #expect(sql.contains("UNSIGNED"))
        #expect(sql.contains("NOT NULL"))
        #expect(sql.contains("COMMENT"))
    }

    @Test("index generation")
    func indexGeneration() {
        let definition = PluginCreateTableDefinition(
            tableName: "t",
            columns: [
                PluginColumnDefinition(name: "email", dataType: "VARCHAR(255)")
            ],
            indexes: [
                PluginIndexDefinition(name: "idx_email", columns: ["email"], isUnique: true)
            ]
        )

        let sql = mysqlCreateTableSQL(definition: definition, isMariaDB: false)!
        #expect(sql.contains("UNIQUE INDEX `idx_email` (`email`)"))
    }

    @Test("foreign key generation")
    func foreignKeyGeneration() {
        let definition = PluginCreateTableDefinition(
            tableName: "orders",
            columns: [
                PluginColumnDefinition(name: "user_id", dataType: "INT", isNullable: false)
            ],
            foreignKeys: [
                PluginForeignKeyDefinition(
                    name: "fk_user",
                    columns: ["user_id"],
                    referencedTable: "users",
                    referencedColumns: ["id"],
                    onDelete: "CASCADE",
                    onUpdate: "NO ACTION"
                )
            ]
        )

        let sql = mysqlCreateTableSQL(definition: definition, isMariaDB: false)!
        #expect(sql.contains("CONSTRAINT `fk_user` FOREIGN KEY (`user_id`)"))
        #expect(sql.contains("REFERENCES `users` (`id`)"))
        #expect(sql.contains("ON DELETE CASCADE"))
    }

    @Test("backtick in table name is escaped")
    func backtickEscaping() {
        let definition = PluginCreateTableDefinition(
            tableName: "my`table",
            columns: [PluginColumnDefinition(name: "col`name", dataType: "INT")]
        )

        let sql = mysqlCreateTableSQL(definition: definition, isMariaDB: false)!
        #expect(sql.contains("`my``table`"))
        #expect(sql.contains("`col``name`"))
    }
}

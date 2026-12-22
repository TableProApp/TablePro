//
//  PostgreSQLColumnClausesTests.swift
//  TableProTests
//

import Foundation
import TableProPluginKit
import TableProPostgreSQLCore
import Testing

struct PostgreSQLColumnClausesTests {
    private func column(
        dataType: String = "geometry",
        ddlSpelling: String? = nil,
        defaultValue: String? = nil,
        ddlDefault: String? = nil,
        generationExpression: String? = nil,
        ddlGenerationExpression: String? = nil,
        autoIncrement: Bool = false
    ) -> PluginColumnDefinition {
        PluginColumnDefinition(
            name: "shape",
            dataType: dataType,
            defaultValue: defaultValue,
            autoIncrement: autoIncrement,
            generationExpression: generationExpression,
            generationKind: generationExpression == nil ? nil : .stored,
            ddlSpelling: ddlSpelling,
            ddlDefault: ddlDefault,
            ddlGenerationExpression: ddlGenerationExpression
        )
    }

    @Test("The server's type spelling is written, schema and modifier included")
    func writesServerTypeSpelling() {
        let type = PostgreSQLColumnClauses.type(for: column(ddlSpelling: "public.geometry(Point,4326)"))
        #expect(type == "public.geometry(Point,4326)")
    }

    @Test("An enum, a composite and a quoted type are written as the catalog spells them, never as the classified type")
    func writesCatalogSpellingOverClassifiedType() {
        let cases: [(dataType: String, ddlSpelling: String)] = [
            ("ENUM", "\"Mixed Case\".\"My Status\""),
            ("ENUM[]", "\"Mixed Case\".\"My Status\"[]"),
            ("addr", "public.addr"),
            ("ARRAY", "public.pair[]"),
            ("CHARACTER", "character(10)"),
            ("TEXT", "\"Mixed Case\".postal")
        ]
        for testCase in cases {
            let type = PostgreSQLColumnClauses.type(
                for: column(dataType: testCase.dataType, ddlSpelling: testCase.ddlSpelling)
            )
            #expect(type == testCase.ddlSpelling, "\(testCase.dataType)")
        }
    }

    @Test("A column with no catalog spelling writes its declared type")
    func fallsBackToDataType() {
        #expect(PostgreSQLColumnClauses.type(for: column(dataType: "VARCHAR(20)")) == "VARCHAR(20)")
    }

    @Test("An auto-increment column becomes a serial type from whichever spelling was chosen")
    func autoIncrementRewritesChosenSpelling() {
        let cases: [(dataType: String, ddlSpelling: String?, expected: String)] = [
            ("BIGINT", nil, "BIGSERIAL"),
            ("INT8", nil, "BIGSERIAL"),
            ("INTEGER", nil, "SERIAL"),
            ("BIGINT", "bigint", "BIGSERIAL"),
            ("INTEGER", "integer", "SERIAL")
        ]
        for testCase in cases {
            let type = PostgreSQLColumnClauses.type(
                for: column(dataType: testCase.dataType, ddlSpelling: testCase.ddlSpelling, autoIncrement: true)
            )
            #expect(type == testCase.expected, "\(testCase.dataType) / \(testCase.ddlSpelling ?? "nil")")
        }
    }

    @Test("An altered type takes the server's spelling and never a serial pseudo-type")
    func alteredTypeUsesSpellingWithoutSerial() {
        #expect(PostgreSQLColumnClauses.alteredType(for: column(dataType: "ENUM", ddlSpelling: "app.order_status")) == "app.order_status")
        #expect(PostgreSQLColumnClauses.alteredType(for: column(dataType: "BIGINT", autoIncrement: true)) == "BIGINT")
        #expect(PostgreSQLColumnClauses.alteredType(for: column(dataType: "TEXT")) == "TEXT")
    }

    @Test("A qualified default is written over the one read under the source's path")
    func writesQualifiedDefault() {
        let clause = PostgreSQLColumnClauses.defaultExpression(
            for: column(defaultValue: "'new'::status", ddlDefault: "'new'::public.status")
        )
        #expect(clause == "'new'::public.status")
    }

    @Test("A default with no qualified spelling is written as read")
    func defaultWithoutSpellingIsWrittenAsRead() {
        let clause = PostgreSQLColumnClauses.defaultExpression(
            for: column(defaultValue: "nextval('orders_id_seq'::regclass)")
        )
        #expect(clause == "nextval('orders_id_seq'::regclass)")
        #expect(PostgreSQLColumnClauses.defaultExpression(for: column()) == nil)
    }

    @Test("A generation expression prefers the qualified spelling and treats an empty one as none")
    func generationExpressionChoice() {
        let qualified = PostgreSQLColumnClauses.generationExpression(
            for: column(generationExpression: "st_x(shape)", ddlGenerationExpression: "public.st_x(shape)")
        )
        #expect(qualified == "public.st_x(shape)")
        #expect(PostgreSQLColumnClauses.generationExpression(for: column(generationExpression: "st_x(shape)")) == "st_x(shape)")
        #expect(PostgreSQLColumnClauses.generationExpression(for: column(generationExpression: "")) == nil)
    }

    // MARK: - Identity

    private func identityColumn(
        _ identity: PluginIdentityOptions?,
        dataType: String = "integer",
        isNullable: Bool = false,
        defaultValue: String? = nil,
        autoIncrement: Bool = true
    ) -> PluginColumnDefinition {
        PluginColumnDefinition(
            name: "id",
            dataType: dataType,
            isNullable: isNullable,
            defaultValue: defaultValue,
            autoIncrement: autoIncrement,
            generationExpression: nil,
            generationKind: nil,
            ddlSpelling: nil,
            ddlDefault: nil,
            ddlGenerationExpression: nil,
            ddlCollation: nil,
            columnCheck: nil,
            identity: identity
        )
    }

    private static let always = PluginIdentityOptions(seed: "1000", increment: "5", kind: .always)
    private static let byDefault = PluginIdentityOptions(seed: "", increment: "", kind: .byDefault)

    @Test("An identity column keeps its declared type and writes its kind, with the options it read")
    func identityClause() {
        let always = identityColumn(Self.always, dataType: "bigint")
        #expect(PostgreSQLColumnClauses.type(for: always) == "bigint")
        #expect(PostgreSQLColumnClauses.identityClause(for: always)
            == "GENERATED ALWAYS AS IDENTITY (START WITH 1000 INCREMENT BY 5)")
        let byDefault = identityColumn(Self.byDefault)
        #expect(PostgreSQLColumnClauses.type(for: byDefault) == "integer")
        #expect(PostgreSQLColumnClauses.identityClause(for: byDefault) == "GENERATED BY DEFAULT AS IDENTITY")
    }

    @Test("Auto increment with no kind, or on a server before 10, is still a serial")
    func serialWithoutKind() {
        let noKind = identityColumn(PluginIdentityOptions(seed: "1", increment: "1"), dataType: "BIGINT")
        #expect(PostgreSQLColumnClauses.type(for: noKind) == "BIGSERIAL")
        #expect(PostgreSQLColumnClauses.identityClause(for: noKind) == nil)
        let oldServer = identityColumn(Self.always)
        #expect(PostgreSQLColumnClauses.type(for: oldServer, hasIdentityColumns: false) == "SERIAL")
        #expect(PostgreSQLColumnClauses.identityClause(for: oldServer, hasIdentityColumns: false) == nil)
        #expect(PostgreSQLColumnClauses.identityClause(for: identityColumn(Self.always, autoIncrement: false)) == nil)
        // PostgreSQL refuses an identity on any type but smallint, integer and bigint.
        for spelling in ["NUMERIC(10)", "NUMERIC", "numeric(38,0)", "DECIMAL(18)"] {
            let number = identityColumn(Self.always, dataType: spelling)
            #expect(PostgreSQLColumnClauses.type(for: number) == "BIGSERIAL")
            #expect(PostgreSQLColumnClauses.identityClause(for: number) == nil)
        }
    }

    private static let optionCases: [(PluginIdentityOptions, String?)] = [
        (PluginIdentityOptions(seed: "1", increment: "1"), "START WITH 1 INCREMENT BY 1"),
        (PluginIdentityOptions(seed: "-1", increment: "-2"), "START WITH -1 INCREMENT BY -2"),
        (PluginIdentityOptions(seed: "0", increment: "1"), "INCREMENT BY 1"),
        (PluginIdentityOptions(seed: "5", increment: "-1"), "INCREMENT BY -1"),
        (PluginIdentityOptions(seed: "99999999999999999999", increment: "1"), "INCREMENT BY 1"),
        (PluginIdentityOptions(seed: "1", increment: ""), nil),
        (PluginIdentityOptions(seed: "1", increment: "0"), nil),
    ]

    @Test(
        "A START the sequence's default bounds refuse, or one that is not a bigint, is left out",
        arguments: Self.optionCases
    )
    func identityOptions(identity: PluginIdentityOptions, expected: String?) {
        #expect(PostgreSQLColumnClauses.identityOptions(identity) == expected)
    }

    @Test("An identity added to a plain column is ADD GENERATED after the rest, and one taken off goes first")
    func identityAddedOrRemoved() {
        let plain = identityColumn(nil, autoIncrement: false)
        let always = identityColumn(Self.always)
        #expect(PostgreSQLColumnClauses.identityChange(old: plain, new: always)
            == "ADD GENERATED ALWAYS AS IDENTITY (START WITH 1000 INCREMENT BY 5)")
        #expect(PostgreSQLColumnClauses.identityRemoval(old: plain, new: always) == nil)
        #expect(PostgreSQLColumnClauses.identityRemoval(old: always, new: plain) == "DROP IDENTITY IF EXISTS")
        #expect(PostgreSQLColumnClauses.identityChange(old: always, new: plain) == nil)
    }

    @Test("A new kind or increment is SET on the identity, and a side that read none says nothing")
    func identityChanged() {
        let always = identityColumn(Self.always)
        let byDefault = identityColumn(PluginIdentityOptions(seed: "1000", increment: "1", kind: .byDefault))
        #expect(PostgreSQLColumnClauses.identityChange(old: byDefault, new: always)
            == "SET GENERATED ALWAYS SET INCREMENT BY 5")
        #expect(PostgreSQLColumnClauses.identityChange(old: always, new: always) == nil)
        #expect(PostgreSQLColumnClauses.identityChange(old: always, new: identityColumn(
            PluginIdentityOptions(seed: "", increment: "", kind: .always)
        )) == nil)
        let reseeded = identityColumn(PluginIdentityOptions(seed: "1", increment: "5", kind: .always))
        #expect(PostgreSQLColumnClauses.identityChange(old: always, new: reseeded) == "SET START WITH 1")
    }

    @Test("Auto increment with no kind read keeps the identity it replaces")
    func autoIncrementWithoutKindKeepsTheIdentity() {
        let always = identityColumn(Self.always)
        let noKind = identityColumn(nil)
        #expect(PostgreSQLColumnClauses.identityRemoval(old: always, new: noKind) == nil)
        #expect(PostgreSQLColumnClauses.identityChange(old: always, new: noKind) == nil)
    }

    @Test("Modifying a column orders the identity around NOT NULL and the default")
    func modifyOrdersTheIdentity() throws {
        let driver = PostgreSQLPluginDriver(config: DriverConnectionConfig(
            host: "", port: 0, username: "", password: "", database: ""
        ))
        let serial = identityColumn(nil, isNullable: true, defaultValue: "nextval('orders_id_seq'::regclass)",
                                    autoIncrement: false)
        let always = identityColumn(Self.always)

        let added = try #require(driver.generateModifyColumnSQL(
            table: "orders", schema: "app", oldColumn: serial, newColumn: always
        ))
        #expect(added == [
            #"ALTER TABLE "app"."orders" ALTER COLUMN "id" SET NOT NULL"#,
            #"ALTER TABLE "app"."orders" ALTER COLUMN "id" DROP DEFAULT"#,
            #"ALTER TABLE "app"."orders" ALTER COLUMN "id" ADD GENERATED ALWAYS AS IDENTITY"#
                + " (START WITH 1000 INCREMENT BY 5)",
            PostgreSQLColumnClauses.serialSequenceRelease(
                qualifiedTable: #""app"."orders""#, column: "id", readSequence: "orders_id_seq"
            ),
            PostgreSQLColumnClauses.identityRestart(qualifiedTable: #""app"."orders""#, column: "id"),
        ].joined(separator: ";\n"))
        let reseeded = try #require(driver.generateModifyColumnSQL(
            table: "orders", schema: "app", oldColumn: always,
            newColumn: identityColumn(PluginIdentityOptions(seed: "1", increment: "5", kind: .always))
        ))
        #expect(!reseeded.contains("DO $tablepro$"), "an identity that stays one keeps its sequence where it stands")
        let plainKey = identityColumn(nil, autoIncrement: false)
        let fromPlain = try #require(driver.generateModifyColumnSQL(
            table: "orders", schema: "app", oldColumn: plainKey, newColumn: always
        ))
        #expect(!fromPlain.contains("DROP SEQUENCE"), "a sequence no serial default read may still be read by code")
        #expect(fromPlain.hasSuffix(PostgreSQLColumnClauses.identityRestart(qualifiedTable: #""app"."orders""#, column: "id")))

        let removed = try #require(driver.generateModifyColumnSQL(
            table: "orders", schema: "app", oldColumn: always, newColumn: serial
        ))
        #expect(removed.components(separatedBy: ";\n") == [
            #"ALTER TABLE "app"."orders" ALTER COLUMN "id" DROP IDENTITY IF EXISTS"#,
            #"ALTER TABLE "app"."orders" ALTER COLUMN "id" DROP NOT NULL"#,
            #"ALTER TABLE "app"."orders" ALTER COLUMN "id" SET DEFAULT nextval('orders_id_seq'::regclass)"#
        ])
        #expect(PostgreSQLVersionedStatements.identityRemovalRefusal(old: always, new: serial) != nil)
        let plain = identityColumn(nil, isNullable: true, defaultValue: "0", autoIncrement: false)
        #expect(PostgreSQLVersionedStatements.identityRemovalRefusal(old: always, new: plain) == nil)

        let modern = PostgreSQLCapabilities(serverVersion: 170_011)
        #expect(PostgreSQLVersionedStatements.refusal(for: .modifyColumn(old: serial, new: always), capabilities: modern)
            == nil)
        #expect(PostgreSQLVersionedStatements.refusal(for: .modifyColumn(old: always, new: always), capabilities: modern)
            == nil)
        // A server that cannot hold the identity would still lose the serial's default.
        let refusal = PostgreSQLVersionedStatements.refusal(
            for: .modifyColumn(old: serial, new: always), capabilities: PostgreSQLCapabilities(serverVersion: 90_600)
        )
        #expect(refusal?.contains("PostgreSQL 10") == true)
    }

    @Test("Before PostgreSQL 10 a modify adds no identity, which the server cannot hold")
    func modifyAddsNoIdentityBeforeTen() {
        let serial = identityColumn(nil, isNullable: true, defaultValue: "nextval('orders_id_seq'::regclass)",
                                    autoIncrement: false)
        #expect(PostgreSQLColumnClauses.identityChange(
            old: serial, new: identityColumn(Self.always), hasIdentityColumns: false
        ) == nil)
    }

    @Test("The restart names the identity's own sequence and moves it only forward, past keys in its bounds")
    func identityRestart() {
        let sql = PostgreSQLColumnClauses.identityRestart(qualifiedTable: #""app"."orders""#, column: #"Order"Id"#)

        #expect(sql.hasPrefix("DO $tablepro$\nDECLARE\n"))
        #expect(sql.hasSuffix("\nEND\n$tablepro$"))
        #expect(!sql.contains("pg_get_serial_sequence"))
        #expect(sql.contains(#"AND d.refobjid = tp_table AND a.attname = 'Order"Id' AND s.relkind = 'S' AND d.deptype IN ('i', 'a')"#))
        #expect(sql.contains("ORDER BY d.deptype = 'i' DESC LIMIT 1;"))
        #expect(sql.contains(#"CASE WHEN tp_increment > 0 THEN 'max' ELSE 'min' END, 'Order"Id',"#))
        #expect(sql.contains("CASE WHEN tp_kind = 'p' THEN '' ELSE 'ONLY ' END, tp_table::regclass, 'Order\"Id')"))
        #expect(sql.contains("INTO tp_key USING tp_min::pg_catalog.int8, tp_max::pg_catalog.int8;"))
        #expect(sql.contains("AND ((tp_increment > 0 AND tp_key >= tp_last) OR (tp_increment < 0 AND tp_key <= tp_last)) THEN"))
        #expect(sql.contains("EXECUTE pg_catalog.format('SELECT last_value, is_called FROM %s', tp_seq) INTO tp_last, tp_called;"))
        #expect(sql.contains("PERFORM pg_catalog.set_config('row_security', 'off', true);"))
        #expect(sql.contains("PERFORM pg_catalog.set_config('row_security', tp_rls, true);"))
    }

    @Test("The serial a new identity replaces is dropped, or only disowned while something still reads it")
    func serialSequenceRelease() {
        let sql = PostgreSQLColumnClauses.serialSequenceRelease(
            qualifiedTable: #""app"."orders""#, column: "id", readSequence: "app.o'id_seq"
        )

        #expect(sql.hasPrefix("DO $tablepro$\nDECLARE\n"))
        #expect(sql.contains("tp_read pg_catalog.regclass := pg_catalog.to_regclass('app.o''id_seq');"))
        #expect(sql.contains("IF tp_seq IS NOT NULL AND tp_seq = tp_read THEN"))
        #expect(sql.contains("AND d.refobjid = tp_table AND a.attname = 'id' AND s.relkind = 'S' AND d.deptype IN ('a')"))
        #expect(sql.contains("EXECUTE pg_catalog.format('ALTER SEQUENCE %s OWNED BY NONE', tp_seq);"))
        #expect(sql.contains("EXECUTE pg_catalog.format('DROP SEQUENCE %s', tp_seq);"))
    }

    @Test("The sequence a serial default reads comes out of its nextval literal")
    func nextvalSequenceName() {
        #expect(PostgreSQLColumnClauses.nextvalSequenceName("nextval('orders_id_seq'::regclass)") == "orders_id_seq")
        #expect(PostgreSQLColumnClauses.nextvalSequenceName(#"nextval('app."O''s seq"'::regclass)"#) == #"app."O's seq""#)
        #expect(PostgreSQLColumnClauses.nextvalSequenceName("NEXTVAL(('old_seq'::text)::regclass)") == "old_seq")
        #expect(PostgreSQLColumnClauses.nextvalSequenceName("nextval(pick_sequence())") == nil)
        #expect(PostgreSQLColumnClauses.nextvalSequenceName("0") == nil)
    }

    @Test("A name that holds the block's quote gets another")
    func identityRestartQuoteAvoidsTheName() {
        let sql = PostgreSQLColumnClauses.identityRestart(qualifiedTable: #""app"."$tablepro$""#, column: "id")
        #expect(sql.hasPrefix("DO $tablepro1$\n"))
        #expect(sql.hasSuffix("\n$tablepro1$"))
    }

    @Test("The driver restarts each auto-increment column it is given, identity or serial")
    func driverRestartsIdentityColumns() {
        let driver = PostgreSQLPluginDriver(config: DriverConnectionConfig(
            host: "", port: 0, username: "", password: "", database: ""
        ))
        let statements = driver.identityRestartStatements(
            table: "orders",
            schema: "app",
            columns: [
                identityColumn(Self.always), identityColumn(nil), identityColumn(Self.always, autoIncrement: false)
            ]
        )
        let expected = PostgreSQLColumnClauses.identityRestart(qualifiedTable: #""app"."orders""#, column: "id")
        #expect(statements == [expected, expected])
    }
}

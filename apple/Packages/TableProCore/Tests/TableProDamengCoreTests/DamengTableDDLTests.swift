import Foundation
import Testing

@testable import TableProDamengCore

struct DamengTableDDLTests {
    private static func quote(_ name: String) -> String {
        "\"\(name.replacingOccurrences(of: "\"", with: "\"\""))\""
    }

    private static func literal(_ value: String) -> String {
        "'\(value.replacingOccurrences(of: "'", with: "''"))'"
    }

    struct TypeCase: Sendable, CustomTestStringConvertible {
        let dataType: String
        let length: Int?
        let precision: Int?
        let scale: Int?
        let charLength: Int?
        let expected: String

        var testDescription: String { expected }
    }

    // ALL_TAB_COLUMNS fields as DM 8.1 fills them, each with the spelling GET_DDL writes for the column.
    @Test("A column type is spelled the way GET_DDL writes it", arguments: [
        TypeCase(dataType: "VARCHAR", length: 80, precision: nil, scale: 7, charLength: 20, expected: "VARCHAR(20 CHAR)"),
        TypeCase(dataType: "VARCHAR", length: 10, precision: nil, scale: 0, charLength: 10, expected: "VARCHAR(10)"),
        TypeCase(dataType: "NVARCHAR", length: 24, precision: nil, scale: 7, charLength: 6, expected: "NVARCHAR(6 CHAR)"),
        TypeCase(dataType: "NCHAR", length: 4, precision: nil, scale: 0, charLength: 4, expected: "NCHAR(4)"),
        TypeCase(dataType: "CHAR", length: 1, precision: nil, scale: 0, charLength: 1, expected: "CHAR(1)"),
        TypeCase(dataType: "VARBINARY", length: 8_188, precision: nil, scale: 0, charLength: 0, expected: "VARBINARY(8188)"),
        TypeCase(dataType: "DEC", length: 22, precision: 8, scale: 0, charLength: 0, expected: "DEC(8,0)"),
        TypeCase(dataType: "NUMERIC", length: 22, precision: 10, scale: 2, charLength: 0, expected: "NUMERIC(10,2)"),
        TypeCase(dataType: "NUMBER", length: 22, precision: nil, scale: 0, charLength: 0, expected: "NUMBER"),
        TypeCase(dataType: "TIME", length: 5, precision: nil, scale: 0, charLength: 0, expected: "TIME(0)"),
        TypeCase(dataType: "TIMESTAMP", length: 8, precision: nil, scale: 6, charLength: 0, expected: "TIMESTAMP(6)"),
        TypeCase(dataType: "DATETIME", length: 8, precision: nil, scale: 6, charLength: 0, expected: "DATETIME(6)"),
        TypeCase(
            dataType: "DATETIME WITH TIME ZONE", length: 10, precision: nil, scale: 3, charLength: 0,
            expected: "DATETIME(3) WITH TIME ZONE"
        ),
        TypeCase(
            dataType: "TIME WITH TIME ZONE", length: 7, precision: nil, scale: 2, charLength: 0,
            expected: "TIME(2) WITH TIME ZONE"
        ),
        TypeCase(
            dataType: "TIMESTAMP WITH LOCAL TIME ZONE", length: 8, precision: nil, scale: 4_100, charLength: 0,
            expected: "TIMESTAMP(4) WITH LOCAL TIME ZONE"
        ),
        TypeCase(
            dataType: "INTERVAL DAY TO SECOND", length: 24, precision: 3, scale: 2, charLength: 0,
            expected: "INTERVAL DAY(3) TO SECOND(2)"
        ),
        TypeCase(
            dataType: "INTERVAL SECOND", length: 24, precision: 3, scale: 4, charLength: 0,
            expected: "INTERVAL SECOND(3, 4)"
        ),
        TypeCase(
            dataType: "INTERVAL YEAR TO MONTH", length: 12, precision: 3, scale: 6, charLength: 0,
            expected: "INTERVAL YEAR(3) TO MONTH"
        ),
        TypeCase(
            dataType: "INTERVAL HOUR TO MINUTE", length: 24, precision: 4, scale: 6, charLength: 0,
            expected: "INTERVAL HOUR(4) TO MINUTE"
        ),
        TypeCase(dataType: "INTERVAL MONTH", length: 12, precision: 5, scale: 6, charLength: 0, expected: "INTERVAL MONTH(5)"),
        TypeCase(dataType: "INT", length: 4, precision: nil, scale: 0, charLength: 0, expected: "INT"),
        TypeCase(dataType: "BIGINT", length: 8, precision: nil, scale: 0, charLength: 0, expected: "BIGINT"),
        TypeCase(dataType: "DATE", length: 3, precision: nil, scale: 0, charLength: 0, expected: "DATE"),
        TypeCase(dataType: "CLOB", length: 2_147_483_647, precision: nil, scale: 0, charLength: 0, expected: "CLOB"),
        TypeCase(dataType: "FLOAT", length: 8, precision: 53, scale: 0, charLength: 0, expected: "FLOAT")
    ])
    func typeSpelling(_ type: TypeCase) {
        let spelled = DamengColumnType.spelling(
            dataType: type.dataType,
            dataLength: type.length,
            precision: type.precision,
            scale: type.scale,
            charLength: type.charLength
        )
        #expect(spelled == type.expected)
    }

    @Test("A type the server does not size keeps its own spelling")
    func userTypeKeepsCase() {
        let spelled = DamengColumnType.spelling(dataType: "MyType", dataLength: 0, precision: nil, scale: 0, charLength: 0)
        #expect(spelled == "MyType")
    }

    // The rows `tableConstraints` read for a table made with a named key, an unnamed UNIQUE, an unnamed CHECK and a
    // disabled named CHECK.
    private static let constraintRows: [[String?]] = [
        ["CONS134218870", "U", "ENABLED", "VALIDATED", nil, "Code", "NORMAL"],
        ["CONS134218872", "C", "ENABLED", "VALIDATED", "\"d\" < 100", "d", nil],
        ["R1_CHK", "C", "DISABLED", "NOT VALIDATED", " (\"d\" >= 0 AND \"Code\" != 'x''y' )", "Code", nil],
        ["R1_CHK", "C", "DISABLED", "NOT VALIDATED", " (\"d\" >= 0 AND \"Code\" != 'x''y' )", "d", nil],
        ["R1_PK", "P", "ENABLED", "VALIDATED", nil, "Id", "NORMAL"]
    ]

    @Test("Keys come before checks, each kept in catalog order")
    func constraintOrder() {
        let constraints = DamengTableDDL.constraints(from: Self.constraintRows)
        #expect(constraints.map(\.name) == ["R1_PK", "CONS134218870", "CONS134218872", "R1_CHK"])
        #expect(constraints.map(\.kind) == [.primaryKey, .unique, .check, .check])
        #expect(constraints[3].columns == ["Code", "d"])
        #expect(constraints[3].isEnabled == false)
        #expect(constraints[3].isValidated == false)
        #expect(constraints[0].isClustered == false)
    }

    @Test("A generated CONS name is left for the server to choose again")
    func generatedNames() {
        #expect(DamengTableConstraint(name: "CONS134218870", kind: .unique, columns: ["a"]).hasGeneratedName)
        #expect(!DamengTableConstraint(name: "CONSTRAINT_A", kind: .unique, columns: ["a"]).hasGeneratedName)
        #expect(!DamengTableConstraint(name: "CONS", kind: .unique, columns: ["a"]).hasGeneratedName)
        #expect(!DamengTableConstraint(name: "R1_PK", kind: .primaryKey, columns: ["a"]).hasGeneratedName)
    }

    @Test("A key states whether it is clustered")
    func clusteredKey() {
        let rows: [[String?]] = [["CONS134218843", "P", "ENABLED", "VALIDATED", nil, "k", "CLUSTER"]]
        let key = DamengTableDDL.constraints(from: rows)
        #expect(key.map { $0.clause(quote: Self.quote) } == ["CLUSTER PRIMARY KEY (\"k\")"])
    }

    // This text ran on DM 8.1 after the table it was read from was dropped, and GET_DDL then gave the original back.
    @Test("A table is written with its identity, types, default and constraints")
    func createTable() throws {
        let columns = [
            DamengTableColumn(
                name: "Id", type: "INT", defaultValue: nil, isNullable: false,
                identity: DamengIdentity(seed: "5", increment: "2")
            ),
            DamengTableColumn(name: "Code", type: "VARCHAR(20 CHAR)", defaultValue: nil, isNullable: false, identity: nil),
            DamengTableColumn(name: "n", type: "NVARCHAR(6 CHAR)", defaultValue: nil, isNullable: true, identity: nil),
            DamengTableColumn(
                name: "ts", type: "TIMESTAMP(4) WITH LOCAL TIME ZONE", defaultValue: nil, isNullable: true, identity: nil
            ),
            DamengTableColumn(
                name: "iv", type: "INTERVAL DAY(3) TO SECOND(2)", defaultValue: nil, isNullable: true, identity: nil
            ),
            DamengTableColumn(name: "isec", type: "INTERVAL SECOND(3, 4)", defaultValue: nil, isNullable: true, identity: nil),
            DamengTableColumn(name: "d", type: "DEC(8,0)", defaultValue: "(-5)", isNullable: true, identity: nil)
        ]
        let ddl = try DamengTableDDL.createTable(
            qualifiedTable: "\"AUDIT_SCAT_S\".\"AUDIT_SCAT_R1\"",
            columns: columns,
            constraints: DamengTableDDL.constraints(from: Self.constraintRows),
            quote: Self.quote
        )
        #expect(ddl == """
            CREATE TABLE "AUDIT_SCAT_S"."AUDIT_SCAT_R1" (
                "Id" INT IDENTITY(5, 2) NOT NULL,
                "Code" VARCHAR(20 CHAR) NOT NULL,
                "n" NVARCHAR(6 CHAR),
                "ts" TIMESTAMP(4) WITH LOCAL TIME ZONE,
                "iv" INTERVAL DAY(3) TO SECOND(2),
                "isec" INTERVAL SECOND(3, 4),
                "d" DEC(8,0) DEFAULT (-5),
                CONSTRAINT "R1_PK" NOT CLUSTER PRIMARY KEY ("Id"),
                UNIQUE ("Code"),
                CHECK ("d" < 100),
                CONSTRAINT "R1_CHK" CHECK (("d" >= 0 AND "Code" != 'x''y' )) DISABLE
            );
            """)
    }

    @Test("A literal default is written as stored")
    func literalDefault() throws {
        let column = DamengTableColumn(name: "名字", type: "VARCHAR(30)", defaultValue: "'a''b'", isNullable: true, identity: nil)
        #expect(try DamengTableDDL.columnDefinition(column, quote: Self.quote) == "\"名字\" VARCHAR(30) DEFAULT 'a''b'")
    }

    @Test("A default that would end its clause is refused", arguments: ["1, \"x\" INT", "'a'; DROP TABLE t", "/* x */"])
    func unwritableDefault(stored: String) {
        let column = DamengTableColumn(name: "c", type: "INT", defaultValue: stored, isNullable: true, identity: nil)
        #expect(throws: DamengTableDDLError.unwritableDefault(column: "c")) {
            try DamengTableDDL.columnDefinition(column, quote: Self.quote)
        }
    }

    @Test("A type that is not one type is refused")
    func unwritableType() {
        let column = DamengTableColumn(name: "c", type: "INT, \"x\" INT", defaultValue: nil, isNullable: true, identity: nil)
        #expect(throws: DamengTableDDLError.unwritableType(column: "c")) {
            try DamengTableDDL.columnDefinition(column, quote: Self.quote)
        }
    }

    @Test("A check that is not one expression is refused")
    func unwritableCheck() {
        let check = DamengTableConstraint(name: "C1", kind: .check, columns: ["a"], condition: "a > 0); DROP TABLE t; --")
        #expect(throws: DamengTableDDLError.unwritableCheck(constraint: "C1")) {
            try DamengTableDDL.createTable(
                qualifiedTable: "\"S\".\"T\"",
                columns: [DamengTableColumn(name: "a", type: "INT", defaultValue: nil, isNullable: true, identity: nil)],
                constraints: [check],
                quote: Self.quote
            )
        }
    }

    @Test("A table with no columns is refused")
    func noColumns() {
        #expect(throws: DamengTableDDLError.noColumns) {
            try DamengTableDDL.createTable(qualifiedTable: "\"S\".\"T\"", columns: [], constraints: [], quote: Self.quote)
        }
    }

    @Test("A view's comment uses COMMENT ON VIEW")
    func comments() {
        let relation = DamengTableDDL.commentOnRelation(
            qualifiedName: "\"S\".\"V\"", isView: true, comment: "it's", literal: Self.literal
        )
        let column = DamengTableDDL.commentOnColumn(
            qualifiedTable: "\"S\".\"T\"", column: "a\"b", comment: "x", quote: Self.quote, literal: Self.literal
        )
        #expect(relation == "COMMENT ON VIEW \"S\".\"V\" IS 'it''s'")
        #expect(column == "COMMENT ON COLUMN \"S\".\"T\".\"a\"\"b\" IS 'x'")
    }

    @Test("ALL_VIEWS text becomes a CREATE OR REPLACE VIEW that keeps the view's column names")
    func viewFallback() {
        let ddl = DamengTableDDL.createView(
            qualifiedView: "\"S\".\"V\"",
            columns: ["PUBLIC_ID", "Alias"],
            query: " SELECT \"Id\",\"vb\" AS  \"Alias\" FROM S.T WHERE \"a\" > 1",
            quote: Self.quote
        )
        #expect(ddl == """
            CREATE OR REPLACE VIEW "S"."V" ("PUBLIC_ID", "Alias") AS
            SELECT "Id","vb" AS  "Alias" FROM S.T WHERE "a" > 1
            """)
    }
}

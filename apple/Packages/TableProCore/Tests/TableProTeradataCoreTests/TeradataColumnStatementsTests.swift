import TableProTeradataCore
import Testing

struct TeradataColumnStatementsTests {
    private let table = #""shop"."orders""#

    private func modify(_ old: TeradataColumnSpec, _ new: TeradataColumnSpec) -> [String] {
        TeradataColumnStatements.modify(qualifiedTable: table, old: old, new: new)
    }

    @Test("A rename keeps the changes made with it, each in a request of its own")
    func renameWithOtherChanges() {
        let old = TeradataColumnSpec(name: "a", type: "INTEGER")
        let new = TeradataColumnSpec(name: "b", type: "BIGINT", isNullable: false, defaultValue: "0", comment: "it's new")
        #expect(modify(old, new) == [
            #"ALTER TABLE "shop"."orders" RENAME "a" TO "b""#,
            #"ALTER TABLE "shop"."orders" ADD "b" BIGINT DEFAULT 0 NOT NULL"#,
            #"COMMENT ON COLUMN "shop"."orders"."b" IS 'it''s new'"#,
        ])
    }

    @Test("Allowing NULL is written, and never next to another change")
    func allowNull() {
        let old = TeradataColumnSpec(name: "a", type: "INTEGER", isNullable: false, defaultValue: "0")
        #expect(modify(old, TeradataColumnSpec(name: "a", type: "INTEGER", defaultValue: "0")) == [
            #"ALTER TABLE "shop"."orders" ADD "a" NULL"#,
        ])
        #expect(modify(old, TeradataColumnSpec(name: "a", type: "BIGINT")) == [
            #"ALTER TABLE "shop"."orders" ADD "a" NULL"#,
            #"ALTER TABLE "shop"."orders" ADD "a" BIGINT DEFAULT NULL"#,
        ])
    }

    @Test("A change names only what changed, so the rest of the column stays as it is")
    func onlyWhatChanged() {
        let old = TeradataColumnSpec(name: "a", type: "VARCHAR(20)", isNullable: false, comment: "c")
        #expect(modify(old, old).isEmpty)
        #expect(modify(old, TeradataColumnSpec(
            name: "a", type: "VARCHAR(20)", isNullable: false, defaultValue: "'x'", comment: "c"
        )) == [#"ALTER TABLE "shop"."orders" ADD "a" DEFAULT 'x'"#])
        #expect(modify(old, TeradataColumnSpec(name: "a", type: "VARCHAR(20)", isNullable: false)) == [
            #"COMMENT ON COLUMN "shop"."orders"."a" IS ''"#,
        ])
    }

    @Test("Only a column that allows NULL can lose its default")
    func removedDefault() {
        let old = TeradataColumnSpec(name: "a", type: "INTEGER", isNullable: false, defaultValue: "0")
        let required = TeradataColumnSpec(name: "a", type: "INTEGER", isNullable: false)
        let optional = TeradataColumnSpec(name: "a", type: "INTEGER")
        #expect(TeradataColumnStatements.removesDefaultOfRequiredColumn(old: old, new: required))
        #expect(!TeradataColumnStatements.removesDefaultOfRequiredColumn(old: old, new: optional))
        #expect(!TeradataColumnStatements.removesDefaultOfRequiredColumn(old: required, new: required))
    }

    @Test("An added column's comment goes out after it")
    func addedColumnComment() {
        let column = TeradataColumnSpec(name: "a", type: "INTEGER", isNullable: false, comment: "c")
        #expect(TeradataColumnStatements.add(qualifiedTable: table, column: column) == [
            #"ALTER TABLE "shop"."orders" ADD "a" INTEGER NOT NULL"#,
            #"COMMENT ON COLUMN "shop"."orders"."a" IS 'c'"#,
        ])
    }

    @Test("The column read carries each column's comment last")
    func columnsReadComments() {
        #expect(TeradataSchemaQueries.columns(database: "shop", table: "orders")
            .contains("DefaultValue, ColumnId, CommentString FROM DBC.ColumnsV"))
    }
}

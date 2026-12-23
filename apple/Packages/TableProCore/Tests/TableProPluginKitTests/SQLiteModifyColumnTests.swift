import TableProPluginKit
import Testing

struct SQLiteModifyColumnTests {
    private func column(
        _ name: String,
        type: String = "TEXT",
        autoIncrement: Bool = false,
        generationExpression: String? = nil
    ) -> PluginColumnDefinition {
        PluginColumnDefinition(
            name: name, dataType: type, isNullable: true, defaultValue: nil, isPrimaryKey: false,
            autoIncrement: autoIncrement, comment: nil, unsigned: false, onUpdate: nil, charset: nil, collation: nil,
            generationExpression: generationExpression, generationKind: generationExpression == nil ? nil : .virtual
        )
    }

    @Test("A renamed column is one ALTER TABLE, with both names quoted")
    func rename() {
        #expect(SQLiteTableDDL.modifyColumnStatement(
            table: "my \"t\"", oldColumn: column("a"), newColumn: column("b\"")
        ) == #"ALTER TABLE "my ""t""" RENAME COLUMN "a" TO "b""""#)
    }

    @Test("A change past the name has no ALTER TABLE, and a rename does not go out without it")
    func otherChange() {
        for changed in [
            column("a", type: "INTEGER"), column("b", type: "INTEGER"), column("b", autoIncrement: true),
            column("b", generationExpression: "1 + 1"),
        ] {
            #expect(SQLiteTableDDL.needsRebuild(oldColumn: column("a"), newColumn: changed))
            #expect(SQLiteTableDDL.modifyColumnStatement(table: "t", oldColumn: column("a"), newColumn: changed) == nil)
        }
        #expect(!SQLiteTableDDL.needsRebuild(oldColumn: column("a"), newColumn: column("b")))
        #expect(SQLiteTableDDL.modifyColumnStatement(table: "t", oldColumn: column("a"), newColumn: column("a")) == nil)
    }
}

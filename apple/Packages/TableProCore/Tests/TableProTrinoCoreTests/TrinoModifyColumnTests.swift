import TableProTrinoCore
import Testing

struct TrinoModifyColumnTests {
    private func column(
        _ name: String = "id",
        type: String = "integer",
        nullable: Bool = true,
        comment: String? = nil
    ) -> TrinoColumnSpec {
        TrinoColumnSpec(name: name, type: type, nullable: nullable, comment: comment)
    }

    private func modify(_ old: TrinoColumnSpec, _ new: TrinoColumnSpec, on flavor: TrinoServerFlavor = .trino) -> [String]? {
        TrinoDDLSQL.modifyColumn(qualifiedTable: "t", old: old, new: new, flavor: flavor)
    }

    @Test("Allowing NULL is written on its own and next to other changes")
    func allowNull() {
        #expect(modify(column(nullable: false), column()) == [#"ALTER TABLE t ALTER COLUMN "id" DROP NOT NULL"#])
        #expect(modify(column(nullable: false), column("key", type: "bigint", comment: "it's")) == [
            #"ALTER TABLE t RENAME COLUMN "id" TO "key""#,
            #"ALTER TABLE t ALTER COLUMN "key" SET DATA TYPE bigint"#,
            #"ALTER TABLE t ALTER COLUMN "key" DROP NOT NULL"#,
            #"COMMENT ON COLUMN t."key" IS 'it''s'"#,
        ])
    }

    @Test("Refusing NULL is a statement on Presto only, so no part of the change goes out on Trino")
    func refuseNull() {
        #expect(modify(column(), column("key", nullable: false)) == nil)
        #expect(TrinoDDLSQL.requiresUnsupportedNotNull(old: column(), new: column(nullable: false), flavor: .trino))
        #expect(!TrinoDDLSQL.requiresUnsupportedNotNull(old: column(), new: column(nullable: false), flavor: .presto))
        #expect(modify(column(), column(nullable: false), on: .presto) == [
            #"ALTER TABLE t ALTER COLUMN "id" SET NOT NULL"#,
        ])
    }

    @Test("A comment change is refused whole on Presto, which has no statement for it")
    func prestoComment() {
        #expect(modify(column(), column("key", comment: "c"), on: .presto) == nil)
        #expect(TrinoDDLSQL.requiresUnsupportedComment(old: column(), new: column(comment: "c"), flavor: .presto))
        #expect(!TrinoDDLSQL.requiresUnsupportedComment(old: column(), new: column(comment: "c"), flavor: .trino))
    }

    @Test("An unchanged column has nothing to write")
    func unchanged() {
        #expect(modify(column(comment: "c"), column(comment: "c")) == nil)
    }
}

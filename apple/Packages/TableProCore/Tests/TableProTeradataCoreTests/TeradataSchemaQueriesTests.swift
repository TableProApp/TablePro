import TableProTeradataCore
import Testing

struct TeradataSchemaQueriesTests {
    @Test("The table listing reads each object's comment in its third column")
    func listingReadsComments() {
        #expect(TeradataSchemaQueries.listTables(database: "shop") == """
            SELECT TableName, TableKind, CommentString FROM DBC.TablesV \
            WHERE DatabaseName = 'shop' \
            AND TableKind IN ('T', 'O', 'Q', 'V') \
            ORDER BY TableName
            """)
    }
}

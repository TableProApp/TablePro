@testable import TablePro
import Testing

struct QueryParameterTypeInferenceTests {
    private typealias Compared = QueryParameterTypeInference.ComparedColumn
    private typealias Table = QueryParameterTypeInference.TableReference

    @Test("A parameter compared with a column names that column, either side of the operator")
    func comparedColumns() {
        let sql = "SELECT * FROM orders o WHERE o.status = :status AND :since <= placed_at AND total > :min"

        #expect(QueryParameterTypeInference.comparedColumns(in: sql) == [
            "status": Compared(qualifier: "o", column: "status"),
            "since": Compared(qualifier: nil, column: "placed_at"),
            "min": Compared(qualifier: nil, column: "total"),
        ])
    }

    @Test("Text inside a literal or a comment is not a comparison")
    func literalsAndCommentsAreIgnored() {
        let sql = "SELECT 'id = :p' AS note -- total = :p\nFROM users WHERE name = :p"

        #expect(QueryParameterTypeInference.comparedColumns(in: sql) == ["p": Compared(qualifier: nil, column: "name")])
    }

    @Test("The tables a query reads are named with their schema and alias")
    func tableReferences() {
        let sql = "SELECT * FROM public.orders o JOIN customers AS c ON c.id = o.customer_id WHERE c.name = :name"

        #expect(QueryParameterTypeInference.tableReferences(in: sql) == [
            Table(schema: "public", name: "orders", alias: "o"),
            Table(schema: nil, name: "customers", alias: "c"),
        ])
    }

    @Test("A qualified column reads its own table, and tables that disagree give no type")
    func resolveByTable() {
        let tables = [Table(schema: nil, name: "a", alias: nil), Table(schema: nil, name: "b", alias: "bb")]
        let columns: [[String: ColumnType]] = [
            ["id": .integer(rawType: "int4")],
            ["id": .text(rawType: "text"), "total": .decimal(rawType: "numeric")],
        ]
        let compared = [
            "p": Compared(qualifier: "bb", column: "id"),
            "q": Compared(qualifier: nil, column: "id"),
            "r": Compared(qualifier: nil, column: "total"),
        ]

        #expect(QueryParameterTypeInference.resolve(compared, tables: tables, columnTypes: columns) == ["r": .decimal])
    }

    @Test("Numbers, dates and booleans take their type; text, enums and the rest stay String")
    func columnTypes() {
        #expect(QueryParameterTypeInference.type(for: .integer(rawType: "int4")) == .integer)
        #expect(QueryParameterTypeInference.type(for: .decimal(rawType: "numeric")) == .decimal)
        #expect(QueryParameterTypeInference.type(for: .timestamp(rawType: "timestamptz")) == .date)
        #expect(QueryParameterTypeInference.type(for: .boolean(rawType: "bool")) == .boolean)
        #expect(QueryParameterTypeInference.type(for: .text(rawType: "text")) == nil)
    }

    @Test("A type the person chose or a value they typed is never replaced")
    func keepsWhatThePersonSet() {
        let typed = QueryParameter(name: "min", value: "10")
        let chosen = QueryParameter(name: "since", type: .decimal)
        let open = QueryParameter(name: "status")

        let result = QueryParameterTypeInference.applying(
            ["min": .integer, "since": .date, "status": .integer],
            to: [typed, chosen, open]
        )

        #expect(result.map(\.type) == [.string, .decimal, .integer])
    }
}

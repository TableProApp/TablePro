import TableProWeaviateClient
import TableProWeaviateCore
import Testing

struct WeaviateSortTests {
    private func query(sorts: [WeaviateSortSpec]) throws -> String {
        let search = WeaviateParsedSearch(
            collection: "Article", offset: 200, limit: 100, sorts: sorts, filters: [], logicMode: "and",
            propertyNames: ["title", "status"]
        )
        return try WeaviateGraphQL.getQuery(
            collection: search.collection, properties: search.propertyNames, limit: search.limit,
            offset: search.offset, sorts: search.sortableSorts, filters: search.filters,
            logicMode: search.logicMode, schema: [:], includeVector: false
        )
    }

    @Test("A sort breaks ties by the object's id")
    func breaksTiesById() throws {
        let sorted = try query(sorts: [WeaviateSortSpec(column: "status", ascending: false)])
        #expect(sorted.contains(#"sort: [{ path: ["status"] order: desc } { path: ["id"] order: desc }]"#))
    }

    @Test("A sort that names the id is sent as chosen")
    func idIsNamedOnce() throws {
        let sorted = try query(sorts: [WeaviateSortSpec(column: "uuid", ascending: true)])
        #expect(sorted.contains(#"sort: [{ path: ["id"] order: asc }]"#))
    }

    @Test("Without a column Weaviate can sort, the browse has no sort")
    func nothingToSortBy() throws {
        #expect(try !query(sorts: []).contains("sort:"))
        #expect(try !query(sorts: [WeaviateSortSpec(column: "vector", ascending: true)]).contains("sort:"))
    }
}

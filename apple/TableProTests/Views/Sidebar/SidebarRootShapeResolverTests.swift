import TableProPluginKit
import Testing

@testable import TablePro

struct SidebarRootShapeResolverTests {
    // Oracle, Snowflake, BigQuery and Trino list objects inside a schema, so Show All Schemas is their tree.
    @Test("A hierarchical-schema engine shows every schema only under Show All Schemas")
    func hierarchicalFollowsShowAllSchemas() {
        for supportsTree in [true, false] {
            #expect(
                SidebarRootShapeResolver.resolve(
                    groupingStrategy: .hierarchicalSchema,
                    showsAllContainers: true,
                    supportsDatabaseTree: supportsTree
                ) == .hierarchicalSchema
            )
            #expect(
                SidebarRootShapeResolver.resolve(
                    groupingStrategy: .hierarchicalSchema,
                    showsAllContainers: false,
                    supportsDatabaseTree: supportsTree
                ) == .flat
            )
        }
    }

    @Test("Show All Databases gives the database tree when the driver supports one")
    func showAllDatabasesUsesDatabaseTree() {
        for grouping in [GroupingStrategy.byDatabase, .bySchema] {
            #expect(
                SidebarRootShapeResolver.resolve(
                    groupingStrategy: grouping,
                    showsAllContainers: true,
                    supportsDatabaseTree: true
                ) == .databaseTree
            )
        }
    }

    @Test("With Show All Databases off the list stays flat even when the driver supports a tree")
    func browsedDatabaseStaysFlat() {
        #expect(
            SidebarRootShapeResolver.resolve(
                groupingStrategy: .bySchema,
                showsAllContainers: false,
                supportsDatabaseTree: true
            ) == .flat
        )
    }

    // Redis, SQLite, MongoDB and the rest have no tree to offer.
    @Test("A driver with no tree stays flat whatever the option says")
    func unsupportedTreeStaysFlat() {
        for showsAll in [true, false] {
            #expect(
                SidebarRootShapeResolver.resolve(
                    groupingStrategy: .flat,
                    showsAllContainers: showsAll,
                    supportsDatabaseTree: false
                ) == .flat
            )
        }
    }
}

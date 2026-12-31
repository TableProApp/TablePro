//
//  DatabaseTreeSelectionPolicyTests.swift
//  TableProTests
//

import Foundation
import TableProPluginKit
import Testing

@testable import TablePro

struct DatabaseTreeSelectionPolicyTests {
    private func tableRef(_ name: String) -> DatabaseTreeTableRef {
        DatabaseTreeTableRef(
            database: "app",
            schema: "public",
            table: TableInfo(name: name, type: .table, rowCount: nil, schema: "public")
        )
    }

    private func routineRef(_ name: String) -> DatabaseTreeRoutineRef {
        DatabaseTreeRoutineRef(
            database: "app",
            schema: "public",
            routine: RoutineInfo(name: name, kind: .function, schema: "public")
        )
    }

    private func node(_ kind: DatabaseTreeNode.Kind) -> DatabaseTreeNode {
        DatabaseTreeNode(id: "n", kind: kind)
    }

    @Test("Objects are selectable")
    func objectsAreSelectable() {
        #expect(DatabaseTreeSelection.isSelectable(.table(tableRef("users"))))
        #expect(DatabaseTreeSelection.isSelectable(.routine(routineRef("do_thing"))))
        #expect(DatabaseTreeSelection.isSelectable(.recentTable(tableRef("orders"))))
        #expect(DatabaseTreeSelection.isSelectable(.schema(database: "app", schema: "public")))
    }

    /// The two rows that stand for nothing: a loading or error placeholder, and the Recent title.
    @Test("Rows that are not objects refuse selection")
    func placeholdersRefuseSelection() {
        #expect(DatabaseTreeSelection.isSelectable(.status(.loading)) == false)
        #expect(DatabaseTreeSelection.isSelectable(.status(.error("boom"))) == false)
        #expect(DatabaseTreeSelection.isSelectable(.recentSection) == false)
    }

    /// A kind folder under a database or schema is an ordinary row, not an AppKit group header, so
    /// the keyboard has to reach it: arrow keys walk past a row the delegate refuses, which would
    /// leave a collapsed Tables folder openable by mouse only. The flat shape's section title is a
    /// real group row and still refuses.
    @Test("A kind folder is selectable, the flat shape's section title is not")
    func kindFoldersAreSelectable() {
        let group = DatabaseTreeObjectGroup(database: "app", schema: "public", kind: .table)
        #expect(DatabaseTreeSelection.isSelectable(.containerObjectKindSection(group)))
        #expect(DatabaseTreeSelection.isSelectable(.objectKindSection(.table)) == false)
    }

    @Test("A table row resolves to its own reference")
    func tableResolvesToItself() {
        let ref = tableRef("users")
        #expect(DatabaseTreeSelection.tableRef(of: node(.table(ref))) == ref)
    }

    /// A Recent entry is a second row for a table already in the tree, so selecting it opens the
    /// same table through the same path instead of a separate click handler.
    @Test("A Recent row resolves to the table it stands for")
    func recentResolvesToItsTable() {
        let ref = tableRef("orders")
        #expect(DatabaseTreeSelection.tableRef(of: node(.recentTable(ref))) == ref)
    }

    @Test("Rows that are not tables resolve to no reference")
    func nonTablesResolveToNil() {
        #expect(DatabaseTreeSelection.tableRef(of: node(.routine(routineRef("f")))) == nil)
        #expect(DatabaseTreeSelection.tableRef(of: node(.schema(database: "app", schema: "public"))) == nil)
        #expect(DatabaseTreeSelection.tableRef(of: node(.recentSection)) == nil)
    }

    /// Selecting a routine alongside a table must not add the routine to what the context menu and
    /// the export dialog act on, which is a set of tables.
    @Test("A mixed selection yields only the tables in it")
    func mixedSelectionYieldsTablesOnly() {
        let users = tableRef("users")
        let orders = tableRef("orders")
        let nodes = [
            node(.table(users)),
            node(.routine(routineRef("do_thing"))),
            node(.recentTable(orders)),
            node(.status(.loading)),
        ]
        #expect(DatabaseTreeSelection.tableRefs(of: nodes) == [users, orders])
    }

    // MARK: - Click target

    private func tableNode(_ ref: DatabaseTreeTableRef) -> DatabaseTreeNode {
        DatabaseTreeNode(id: ref.id, kind: .table(ref))
    }

    @Test("Picking one table targets it")
    func singlePickTargetsTheTable() {
        let users = tableRef("users")
        #expect(DatabaseTreeSelection.clickTarget(selectedNodes: [tableNode(users)], previousRefs: []) == .table(users))
    }

    @Test("Picking a Redis key targets it")
    func redisPickTargetsTheKey() {
        let key = RedisKeyNode.key(name: "42", fullKey: "user:42", keyType: "hash")
        #expect(DatabaseTreeSelection.clickTarget(selectedNodes: [node(.redisNode(key))], previousRefs: []) == .redis(key))
    }

    @Test("Cmd-clicking a second table extends the selection and targets nothing")
    func extendingSelectionTargetsNothing() {
        let users = tableRef("users")
        let nodes = [tableNode(users), tableNode(tableRef("orders"))]
        #expect(DatabaseTreeSelection.clickTarget(selectedNodes: nodes, previousRefs: [users]) == nil)
    }

    /// A schema row is selectable but is not a table, so a table added beside one is still an
    /// extension. Counting only the table refs would miss this and open the table.
    @Test("Adding a table beside a selected schema targets nothing")
    func addingATableBesideAContainerTargetsNothing() {
        let nodes = [node(.schema(database: "app", schema: "public")), tableNode(tableRef("users"))]
        #expect(DatabaseTreeSelection.clickTarget(selectedNodes: nodes, previousRefs: []) == nil)
    }

    @Test("Narrowing a batch back to one of its tables targets nothing")
    func narrowingTargetsNothing() {
        let users = tableRef("users")
        let previous: Set = [users, tableRef("orders")]
        #expect(DatabaseTreeSelection.clickTarget(selectedNodes: [tableNode(users)], previousRefs: previous) == nil)
    }

    @Test("Selecting a container, or nothing, targets nothing")
    func containerTargetsNothing() {
        let schema = node(.schema(database: "app", schema: "public"))
        #expect(DatabaseTreeSelection.clickTarget(selectedNodes: [schema], previousRefs: []) == nil)
        #expect(DatabaseTreeSelection.clickTarget(selectedNodes: [], previousRefs: []) == nil)
    }

    // MARK: - Object rows

    @Test("Leaf objects count as objects; sections and containers do not")
    func leafObjectsAreDistinguishedFromContainers() {
        let table = tableRef("users")
        let partition = DatabaseTreePartitionRef(
            parent: table,
            partition: PartitionInfo(name: "users_2026", relationType: .table)
        )
        let trigger = DatabaseTreeTriggerRef(
            database: "app",
            schema: "public",
            trigger: TriggerInfo(
                name: "trg_users", timing: "BEFORE", event: "INSERT", statement: "BEGIN END;",
                table: "users", schema: "public"
            )
        )
        let userType = DatabaseTreeUserTypeRef(
            database: "app",
            schema: "public",
            type: UserDefinedTypeInfo(name: "status", kind: .enumeration, schema: "public")
        )
        let serverObject = DatabaseTreeServerObjectRef(
            database: "app",
            schema: "public",
            kind: SidebarServerObjectKind(
                id: "event", displayName: "Event", pluralDisplayName: "Events",
                iconName: "calendar", scope: .container
            ),
            object: ServerObjectInfo(kindId: "event", name: "nightly", schema: "public")
        )
        let redisKey = RedisKeyNode.key(name: "42", fullKey: "user:42", keyType: "hash")
        let redisNamespace = RedisKeyNode.namespace(name: "user", fullPrefix: "user:", children: [], keyCount: 1)
        let group = DatabaseTreeObjectGroup(database: "app", schema: "public", kind: .table)
        let folder = DatabaseTreeFolderRef(
            folder: TableFolder(
                scope: DatabaseScope(connectionId: UUID(), database: "app", schema: "public"),
                name: "Billing"
            ),
            members: []
        )
        let database = DatabaseMetadata.minimal(name: "app")

        #expect(DatabaseTreeSelection.isObject(.table(table)))
        #expect(DatabaseTreeSelection.isObject(.partition(partition)))
        #expect(DatabaseTreeSelection.isObject(.favoriteTable(table)))
        #expect(DatabaseTreeSelection.isObject(.recentTable(table)))
        #expect(DatabaseTreeSelection.isObject(.temporaryTable(table)))
        #expect(DatabaseTreeSelection.isObject(.routine(routineRef("do_thing"))))
        #expect(DatabaseTreeSelection.isObject(.trigger(trigger)))
        #expect(DatabaseTreeSelection.isObject(.userType(userType)))
        #expect(DatabaseTreeSelection.isObject(.serverObject(serverObject)))
        #expect(DatabaseTreeSelection.isObject(.redisNode(redisKey)))

        #expect(!DatabaseTreeSelection.isObject(.database(database)))
        #expect(!DatabaseTreeSelection.isObject(.schema(database: "app", schema: "public")))
        #expect(!DatabaseTreeSelection.isObject(.hierarchicalSchemaSection(schema: "public")))
        #expect(!DatabaseTreeSelection.isObject(.containerObjectKindSection(group)))
        #expect(!DatabaseTreeSelection.isObject(.tableFolder(folder)))
        #expect(!DatabaseTreeSelection.isObject(.objectKindSection(.table)))
        #expect(!DatabaseTreeSelection.isObject(.favoritesSection))
        #expect(!DatabaseTreeSelection.isObject(.recentSection))
        #expect(!DatabaseTreeSelection.isObject(.temporarySection))
        #expect(!DatabaseTreeSelection.isObject(.foldersSection))
        #expect(!DatabaseTreeSelection.isObject(.redisKeysSection))
        #expect(!DatabaseTreeSelection.isObject(.status(.loading)))
        #expect(!DatabaseTreeSelection.isObject(.redisNode(redisNamespace)))
    }
}

//
//  DatabaseTreeDoubleClickIntentTests.swift
//  TableProTests
//

import Foundation
import TableProPluginKit
import Testing

@testable import TablePro

struct DatabaseTreeDoubleClickIntentTests {
    private func tableRef(_ name: String, type: TableInfo.TableType = .table) -> DatabaseTreeTableRef {
        DatabaseTreeTableRef(
            database: "app",
            schema: "public",
            table: TableInfo(name: name, type: type, rowCount: nil, schema: "public")
        )
    }

    private func node(_ kind: DatabaseTreeNode.Kind) -> DatabaseTreeNode {
        DatabaseTreeNode(id: "n", kind: kind)
    }

    @Test("A table row opens permanently")
    func tableRowOpensPermanently() {
        let ref = tableRef("users")
        #expect(
            DatabaseTreeDoubleClickResolver.resolve(node: node(.table(ref)), clickAction: .openInPreviewTab)
                == .openPermanently(ref)
        )
    }

    /// A Recent entry is a second row for a table the tree already lists, so the gesture has to
    /// mean the same thing there.
    @Test("A recent-table row opens permanently")
    func recentTableRowOpensPermanently() {
        let ref = tableRef("orders")
        #expect(
            DatabaseTreeDoubleClickResolver.resolve(node: node(.recentTable(ref)), clickAction: .openInPreviewTab)
                == .openPermanently(ref)
        )
    }

    /// The one row that is both a table and a container. Disclosure belongs to the triangle and to
    /// the Right and Left arrows, so the row's own double-click still opens it.
    @Test("A partitioned table opens rather than disclosing, though it is expandable")
    func partitionedTableOpensRatherThanDiscloses() {
        let ref = tableRef("events", type: .partitionedTable)
        let partitioned = node(.table(ref))

        #expect(partitioned.isExpandable)
        #expect(
            DatabaseTreeDoubleClickResolver.resolve(node: partitioned, clickAction: .openInPreviewTab)
                == .openPermanently(ref)
        )
    }

    @Test("Container rows still toggle their disclosure")
    func containerRowsToggleDisclosure() {
        #expect(
            DatabaseTreeDoubleClickResolver.resolve(node: node(.database(.minimal(name: "shop"))), clickAction: .openInPreviewTab)
                == .toggleDisclosure
        )
        #expect(
            DatabaseTreeDoubleClickResolver
                .resolve(node: node(.schema(database: "shop", schema: "public")), clickAction: .openInPreviewTab) == .toggleDisclosure
        )
        #expect(
            DatabaseTreeDoubleClickResolver.resolve(node: node(.recentSection), clickAction: .openInPreviewTab) == .toggleDisclosure
        )
    }

    @Test("A row that stands for nothing is ignored")
    func placeholderRowIsIgnored() {
        #expect(DatabaseTreeDoubleClickResolver.resolve(node: node(.status(.loading)), clickAction: .openInPreviewTab) == .ignore)
    }

    private var redisKey: RedisKeyNode { .key(name: "42", fullKey: "user:42", keyType: "hash") }

    private var redisNamespace: RedisKeyNode {
        .namespace(name: "user", fullPrefix: "user:", children: [redisKey], keyCount: 1)
    }

    @Test("A Redis key opens whatever a click does, so a closed one can be opened again", arguments: TableClickAction.allCases)
    func redisKeyOpens(clickAction: TableClickAction) {
        #expect(
            DatabaseTreeDoubleClickResolver.resolve(node: node(.redisNode(redisKey)), clickAction: clickAction)
                == .openRedis(redisKey)
        )
    }

    @Test("A Redis namespace filters where a click only selects, and discloses where a click filters")
    func redisNamespaceFollowsTheClickAction() {
        let namespace = node(.redisNode(redisNamespace))
        #expect(
            DatabaseTreeDoubleClickResolver.resolve(node: namespace, clickAction: .selectOnly)
                == .openRedis(redisNamespace)
        )
        for clickAction in [TableClickAction.openInPreviewTab, .openInNewTab] {
            #expect(
                DatabaseTreeDoubleClickResolver.resolve(node: namespace, clickAction: clickAction) == .toggleDisclosure
            )
        }
    }
}

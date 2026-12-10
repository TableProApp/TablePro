import Foundation
import TableProConnectionLibrary
@testable import TableProMobile
import TableProModels
import Testing

@Suite("Connection list row")
struct ConnectionListRowModelTests {
    private let prod = ConnectionTag(name: "prod", color: .red)
    private let eu = ConnectionTag(name: "eu", color: .blue)
    private let billing = ConnectionTag(name: "billing", color: .green)

    @Test("Two tags are named, the rest are counted, and all of them are spoken")
    func tagsAreCapped() {
        let connection = DatabaseConnection(name: "Prod", type: .postgresql, tagIds: [prod.id, eu.id, billing.id])

        let row = ConnectionListRowModel(connection: connection, section: .connections, tags: [prod, eu, billing], groups: [])

        #expect(row.tags.map(\.name) == ["prod", "eu"])
        #expect(row.hiddenTagCount == 1)
        #expect(row.accessibilityLabel.contains("billing"))
    }

    @Test("Only a Favorites or Recent row names the group, because a tree row already sits under it")
    func groupLabelOnAliasRows() {
        let group = ConnectionGroup(name: "Acme", color: .purple, iconName: "building.2")
        let connection = DatabaseConnection(name: "Prod", type: .mysql, groupId: group.id)

        let treeRow = ConnectionListRowModel(connection: connection, section: .connections, tags: [], groups: [group])
        let favoriteRow = ConnectionListRowModel(connection: connection, section: .favorites, tags: [], groups: [group])
        let recentRow = ConnectionListRowModel(connection: connection, section: .recent, tags: [], groups: [group])

        #expect(treeRow.groupLabel == nil)
        #expect(favoriteRow.groupLabel == ConnectionListGroupLabel(name: "Acme", color: .purple, iconName: "building.2"))
        #expect(recentRow.groupLabel?.name == "Acme")
    }

    @Test("A row carries the custom icon, and VoiceOver still names the engine")
    func rowCarriesIconAndSpeaksEngine() {
        let connection = DatabaseConnection(name: "Prod", type: .postgresql, color: .red, iconName: "flame")

        let row = ConnectionListRowModel(connection: connection, section: .connections, tags: [], groups: [])

        #expect(row.iconName == "flame")
        #expect(row.type == .postgresql)
        #expect(row.color == .red)
        #expect(row.accessibilityLabel.contains(DatabaseType.postgresql.mobileDisplayName))
    }

    @Test("An unnamed connection is titled by its host, and nothing is joined with a middle dot")
    func titleAndSeparators() {
        let connection = DatabaseConnection(type: .mysql, host: "db.acme.io", tagIds: [prod.id], isFavorite: true)

        let row = ConnectionListRowModel(connection: connection, section: .connections, tags: [prod], groups: [])

        #expect(row.title == "db.acme.io")
        #expect(!row.accessibilityLabel.contains("·"))
    }

    @Test("A row whose session holds a transaction says so after Favorite, since its mark is not read on its own")
    func transactionIsSpokenAfterFavorite() {
        let connection = DatabaseConnection(name: "Prod", type: .postgresql, isFavorite: true)

        let holding = ConnectionListRowModel(
            connection: connection,
            section: .connections,
            tags: [],
            groups: [],
            holdsTransaction: true
        )
        let idle = ConnectionListRowModel(connection: connection, section: .connections, tags: [], groups: [])

        #expect(holding.holdsTransaction)
        #expect(holding.accessibilityLabel.hasSuffix(
            [String(localized: "Favorite"), String(localized: "Transaction open")].joined(separator: ", ")
        ))
        #expect(!idle.holdsTransaction)
        #expect(!idle.accessibilityLabel.contains(String(localized: "Transaction open")))
    }

    @Test("The environment and the labels share one line of text, and VoiceOver hears the live session")
    func environmentAndStatus() {
        let connection = DatabaseConnection(
            name: "Orders",
            type: .postgresql,
            host: "orders-db",
            additionalFields: [ConnectionEnvironment.fieldKey: ConnectionEnvironment.production.rawValue],
            tagIds: [prod.id]
        )

        let live = ConnectionListRowModel(
            connection: connection,
            section: .connections,
            tags: [prod],
            groups: [],
            status: .connected
        )
        let closed = ConnectionListRowModel(connection: connection, section: .connections, tags: [prod], groups: [])

        #expect(live.environment == .production)
        #expect(live.captionText == [ConnectionEnvironment.production.displayName, "prod"].joined(separator: ", "))
        #expect(live.accessibilityLabel.contains(ConnectionEnvironment.production.accessibilityName ?? "-"))
        #expect(live.status == .connected)
        #expect(live.accessibilityLabel != closed.accessibilityLabel)
    }

    @Test("A row that opens only on a Mac is marked, and VoiceOver names the engine and the reason")
    func macOnlyRowIsMarked() {
        let cassandra = DatabaseConnection(name: "Events", type: .cassandra, host: "db.acme.io")
        let socket = DatabaseConnection(
            name: "Local",
            type: .mysql,
            host: "localhost",
            additionalFields: [MySQLLocalSocket.fieldKey: "/tmp/mysql.sock"]
        )
        let postgres = DatabaseConnection(name: "Prod", type: .postgresql, host: "db.acme.io")

        let cassandraRow = ConnectionListRowModel(connection: cassandra, section: .connections, tags: [], groups: [])
        let socketRow = ConnectionListRowModel(connection: socket, section: .favorites, tags: [], groups: [])
        let postgresRow = ConnectionListRowModel(connection: postgres, section: .connections, tags: [], groups: [])

        #expect(cassandraRow.isMacOnly)
        #expect(socketRow.isMacOnly)
        #expect(postgresRow.isMacOnly == false)
        #expect(cassandraRow.accessibilityLabel.contains("Cassandra"))
        #expect(cassandraRow.accessibilityLabel.contains(MacOnlyConnection.status))
        #expect(socketRow.accessibilityLabel.contains(MacOnlyConnection.status))
        #expect(postgresRow.accessibilityLabel.contains(MacOnlyConnection.status) == false)
    }
}

import Foundation
@testable import TablePro
import Testing

struct WorkspaceRailGroupingTests {
    private static let alpha = UUID(uuidString: "00000000-0000-0000-0000-0000000000A1")
    private static let beta = UUID(uuidString: "00000000-0000-0000-0000-0000000000B2")
    private static let gamma = UUID(uuidString: "00000000-0000-0000-0000-0000000000C3")

    private func connections() throws -> (UUID, UUID, UUID) {
        (try #require(Self.alpha), try #require(Self.beta), try #require(Self.gamma))
    }

    @Test("A connection's entries gather under it at the rank of its first entry")
    func entriesGatherUnderTheirConnection() throws {
        let (alpha, beta, _) = try connections()
        let alphaApp = WorkspaceID(connectionId: alpha, container: "app")
        let betaApp = WorkspaceID(connectionId: beta, container: "app")
        let alphaLogs = WorkspaceID(connectionId: alpha, container: "logs")

        let groups = WorkspaceRailGrouping.groups([alphaApp, betaApp, alphaLogs])

        #expect(groups == [
            WorkspaceRailGroup(connectionId: alpha, members: [alphaApp, alphaLogs]),
            WorkspaceRailGroup(connectionId: beta, members: [betaApp]),
        ])
        #expect(WorkspaceRailGrouping.flattened(groups) == [alphaApp, alphaLogs, betaApp])
    }

    @Test("Only a connection with more than one entry lists its entries as rows")
    func membersShowFromTwoEntries() throws {
        let (alpha, beta, _) = try connections()
        let groups = WorkspaceRailGrouping.groups([
            WorkspaceID(connectionId: alpha, container: "app"),
            WorkspaceID(connectionId: alpha, container: "logs"),
            WorkspaceID(connectionId: beta, container: "app"),
        ])

        #expect(groups.map(\.showsMembers) == [true, false])
    }

    @Test("An empty rail has no groups")
    func emptyRailHasNoGroups() {
        #expect(WorkspaceRailGrouping.groups([]).isEmpty)
    }

    @Test("Moving a connection carries every one of its entries")
    func movingAConnectionCarriesItsEntries() throws {
        let (alpha, beta, gamma) = try connections()
        let alphaApp = WorkspaceID(connectionId: alpha, container: "app")
        let alphaLogs = WorkspaceID(connectionId: alpha, container: "logs")
        let betaApp = WorkspaceID(connectionId: beta, container: "app")
        let gammaApp = WorkspaceID(connectionId: gamma, container: "app")
        let order = [alphaApp, alphaLogs, betaApp, gammaApp]

        #expect(WorkspaceRailGrouping.movingConnection(alpha, toGroupIndex: 3, in: order) == [betaApp, gammaApp, alphaApp, alphaLogs])
        #expect(WorkspaceRailGrouping.movingConnection(gamma, toGroupIndex: 0, in: order) == [gammaApp, alphaApp, alphaLogs, betaApp])
        #expect(WorkspaceRailGrouping.movingConnection(beta, toGroupIndex: 1, in: order) == order)
    }

    @Test("A move past either end lands at that end")
    func outOfRangeMovesClamp() throws {
        let (alpha, beta, _) = try connections()
        let alphaApp = WorkspaceID(connectionId: alpha, container: "app")
        let betaApp = WorkspaceID(connectionId: beta, container: "app")

        #expect(WorkspaceRailGrouping.movingConnection(alpha, toGroupIndex: 99, in: [alphaApp, betaApp]) == [betaApp, alphaApp])
        #expect(WorkspaceRailGrouping.movingConnection(beta, toGroupIndex: -4, in: [alphaApp, betaApp]) == [betaApp, alphaApp])
    }

    @Test("An entry moves only among its own connection's entries")
    func memberMovesStayInTheirGroup() throws {
        let (alpha, beta, _) = try connections()
        let alphaApp = WorkspaceID(connectionId: alpha, container: "app")
        let alphaLogs = WorkspaceID(connectionId: alpha, container: "logs")
        let alphaMetrics = WorkspaceID(connectionId: alpha, container: "metrics")
        let betaApp = WorkspaceID(connectionId: beta, container: "app")
        let order = [alphaApp, alphaLogs, alphaMetrics, betaApp]

        #expect(WorkspaceRailGrouping.movingMember(alphaMetrics, toMemberIndex: 0, in: order) == [alphaMetrics, alphaApp, alphaLogs, betaApp])
        #expect(WorkspaceRailGrouping.movingMember(alphaApp, toMemberIndex: 9, in: order) == [alphaLogs, alphaMetrics, alphaApp, betaApp])
    }

    @Test("A move naming a connection or entry the rail does not hold changes nothing")
    func unknownMovesChangeNothing() throws {
        let (alpha, beta, gamma) = try connections()
        let alphaApp = WorkspaceID(connectionId: alpha, container: "app")
        let betaApp = WorkspaceID(connectionId: beta, container: "app")
        let order = [alphaApp, betaApp]

        #expect(WorkspaceRailGrouping.movingConnection(gamma, toGroupIndex: 0, in: order) == order)
        #expect(WorkspaceRailGrouping.movingMember(WorkspaceID(connectionId: gamma, container: "x"), toMemberIndex: 0, in: order) == order)
    }

    @Test("The list draws a connection row per connection, with entry rows only under a connection that has several")
    func listNodesNestEntries() throws {
        let (alpha, beta, _) = try connections()
        let alphaApp = WorkspaceID(connectionId: alpha, container: "app")
        let alphaLogs = WorkspaceID(connectionId: alpha, container: "logs")
        let betaApp = WorkspaceID(connectionId: beta, container: "app")

        let nodes = WorkspaceRailGrouping.nodes([alphaApp, betaApp, alphaLogs], presentation: .list)

        #expect(nodes.map(\.row) == [.connection(alpha), .connection(beta)])
        #expect(nodes.map(\.children) == [[.entry(alphaApp), .entry(alphaLogs)], []])
    }

    @Test("Tiles are one per entry, and only the ends of a connection's stack open or close its group")
    func tileNodesMarkGroupEnds() throws {
        let (alpha, beta, _) = try connections()
        let alphaApp = WorkspaceID(connectionId: alpha, container: "app")
        let alphaLogs = WorkspaceID(connectionId: alpha, container: "logs")
        let alphaMetrics = WorkspaceID(connectionId: alpha, container: "metrics")
        let betaApp = WorkspaceID(connectionId: beta, container: "app")

        let nodes = WorkspaceRailGrouping.nodes([alphaApp, alphaLogs, alphaMetrics, betaApp], presentation: .tiles)

        #expect(nodes.map(\.row) == [.entry(alphaApp), .entry(alphaLogs), .entry(alphaMetrics), .entry(betaApp)])
        #expect(nodes.map(\.opensGroup) == [true, false, false, true])
        #expect(nodes.map(\.closesGroup) == [false, false, true, true])
        #expect(nodes.allSatisfy { $0.children.isEmpty })
    }

    @Test("A lone entry is shown by its connection's row in the list and by its own tile")
    func rowShowingAnEntry() throws {
        let (alpha, beta, _) = try connections()
        let alphaApp = WorkspaceID(connectionId: alpha, container: "app")
        let alphaLogs = WorkspaceID(connectionId: alpha, container: "logs")
        let betaApp = WorkspaceID(connectionId: beta, container: "app")
        let order = [alphaApp, alphaLogs, betaApp]

        #expect(WorkspaceRailGrouping.row(showing: alphaLogs, presentation: .list, in: order) == .entry(alphaLogs))
        #expect(WorkspaceRailGrouping.row(showing: betaApp, presentation: .list, in: order) == .connection(beta))
        #expect(WorkspaceRailGrouping.row(showing: betaApp, presentation: .tiles, in: order) == .entry(betaApp))
    }

    @Test("A connection row opens the entry its connection was browsing, else its first")
    func connectionRowOpensTheBrowsedEntry() throws {
        let (alpha, beta, gamma) = try connections()
        let alphaApp = WorkspaceID(connectionId: alpha, container: "app")
        let alphaLogs = WorkspaceID(connectionId: alpha, container: "logs")
        let betaApp = WorkspaceID(connectionId: beta, container: "app")
        let order = [alphaApp, alphaLogs, betaApp]

        #expect(WorkspaceRailGrouping.workspace(openedBy: .connection(alpha), browsed: alphaLogs, in: order) == alphaLogs)
        #expect(WorkspaceRailGrouping.workspace(openedBy: .connection(alpha), browsed: betaApp, in: order) == alphaApp)
        #expect(WorkspaceRailGrouping.workspace(openedBy: .connection(alpha), browsed: nil, in: order) == alphaApp)
        #expect(WorkspaceRailGrouping.workspace(openedBy: .entry(alphaLogs), browsed: nil, in: order) == alphaLogs)
        #expect(WorkspaceRailGrouping.workspace(openedBy: .connection(gamma), browsed: nil, in: order) == nil)
    }

    @Test("A connection's only tile lands between connections, never inside another's stack")
    func loneTileMovesItsConnection() throws {
        let (alpha, beta, gamma) = try connections()
        let alphaApp = WorkspaceID(connectionId: alpha, container: "app")
        let alphaLogs = WorkspaceID(connectionId: alpha, container: "logs")
        let betaApp = WorkspaceID(connectionId: beta, container: "app")
        let gammaApp = WorkspaceID(connectionId: gamma, container: "app")
        let order = [alphaApp, alphaLogs, betaApp, gammaApp]

        #expect(WorkspaceRailGrouping.movingTile(gammaApp, aboveRow: 0, in: order) == [gammaApp, alphaApp, alphaLogs, betaApp])
        #expect(WorkspaceRailGrouping.movingTile(betaApp, aboveRow: 4, in: order) == [alphaApp, alphaLogs, gammaApp, betaApp])
        #expect(WorkspaceRailGrouping.movingTile(gammaApp, aboveRow: 1, in: order) == nil)
    }

    @Test("One of several tiles moves only within its own connection's stack")
    func stackedTileStaysInItsStack() throws {
        let (alpha, beta, _) = try connections()
        let alphaApp = WorkspaceID(connectionId: alpha, container: "app")
        let alphaLogs = WorkspaceID(connectionId: alpha, container: "logs")
        let betaApp = WorkspaceID(connectionId: beta, container: "app")
        let order = [betaApp, alphaApp, alphaLogs]

        #expect(WorkspaceRailGrouping.movingTile(alphaLogs, aboveRow: 1, in: order) == [betaApp, alphaLogs, alphaApp])
        #expect(WorkspaceRailGrouping.movingTile(alphaApp, aboveRow: 3, in: order) == [betaApp, alphaLogs, alphaApp])
        #expect(WorkspaceRailGrouping.movingTile(alphaApp, aboveRow: 0, in: order) == nil)
    }
}


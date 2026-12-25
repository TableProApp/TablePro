//
//  WorkspaceRailGrouping.swift
//  TablePro
//

import Foundation

// Wide enough for a name, the rail lists connections with their entries under them; narrower, it shows one tile per entry.
internal enum WorkspaceRailPresentation: Equatable, Sendable {
    case list
    case tiles
}

internal enum WorkspaceRailRow: Hashable, Sendable {
    case connection(UUID)
    case entry(WorkspaceID)
}

internal struct WorkspaceRailNode: Equatable, Sendable {
    internal let row: WorkspaceRailRow
    internal let children: [WorkspaceRailRow]
    // Tiles only: a connection's tiles sit closer to each other than to the next connection's.
    internal let opensGroup: Bool
    internal let closesGroup: Bool
}

internal struct WorkspaceRailGroup: Equatable {
    internal let connectionId: UUID
    internal let members: [WorkspaceID]

    // A connection with one entry draws only its connection row, with the container as its second line.
    internal var showsMembers: Bool { members.count > 1 }
}

// One answer for the rail's rows, its keyboard cycle and its reorder, so they cannot disagree on what a group is.
internal enum WorkspaceRailGrouping {
    // A connection sits where its first entry ranks, and its entries keep their rank order under it.
    internal static func groups(_ order: [WorkspaceID]) -> [WorkspaceRailGroup] {
        var connectionOrder: [UUID] = []
        var members: [UUID: [WorkspaceID]] = [:]
        for id in order {
            if members[id.connectionId] == nil {
                connectionOrder.append(id.connectionId)
            }
            members[id.connectionId, default: []].append(id)
        }
        return connectionOrder.map { WorkspaceRailGroup(connectionId: $0, members: members[$0] ?? []) }
    }

    internal static func flattened(_ groups: [WorkspaceRailGroup]) -> [WorkspaceID] {
        groups.flatMap(\.members)
    }

    // Moves every entry of one connection together, ahead of the group now at `groupIndex`.
    internal static func movingConnection(
        _ connectionId: UUID,
        toGroupIndex groupIndex: Int,
        in order: [WorkspaceID]
    ) -> [WorkspaceID] {
        var result = groups(order)
        guard let source = result.firstIndex(where: { $0.connectionId == connectionId }) else { return flattened(result) }
        let moved = result.remove(at: source)
        let target = groupIndex > source ? groupIndex - 1 : groupIndex
        result.insert(moved, at: min(max(target, 0), result.count))
        return flattened(result)
    }

    // An entry moves only among its own connection's entries.
    internal static func movingMember(
        _ id: WorkspaceID,
        toMemberIndex memberIndex: Int,
        in order: [WorkspaceID]
    ) -> [WorkspaceID] {
        var result = groups(order)
        guard let index = result.firstIndex(where: { $0.connectionId == id.connectionId }) else { return flattened(result) }
        let members = WorkspaceRailOrdering.reordered(result[index].members, moving: id, toRow: memberIndex)
        result[index] = WorkspaceRailGroup(connectionId: id.connectionId, members: members)
        return flattened(result)
    }

    internal static func nodes(_ order: [WorkspaceID], presentation: WorkspaceRailPresentation) -> [WorkspaceRailNode] {
        groups(order).flatMap { group -> [WorkspaceRailNode] in
            switch presentation {
            case .list:
                let children = group.showsMembers ? group.members.map(WorkspaceRailRow.entry) : []
                return [WorkspaceRailNode(
                    row: .connection(group.connectionId),
                    children: children,
                    opensGroup: true,
                    closesGroup: true
                )]
            case .tiles:
                return group.members.enumerated().map { index, id in
                    WorkspaceRailNode(
                        row: .entry(id),
                        children: [],
                        opensGroup: index == 0,
                        closesGroup: index == group.members.count - 1
                    )
                }
            }
        }
    }

    // The row that stands for an entry: a lone entry is drawn by its connection's row in the list.
    internal static func row(
        showing workspace: WorkspaceID,
        presentation: WorkspaceRailPresentation,
        in order: [WorkspaceID]
    ) -> WorkspaceRailRow {
        guard presentation == .list,
              let group = groups(order).first(where: { $0.connectionId == workspace.connectionId }),
              !group.showsMembers
        else { return .entry(workspace) }
        return .connection(workspace.connectionId)
    }

    // A connection row opens the entry its connection was last browsing, else its first.
    internal static func workspace(
        openedBy row: WorkspaceRailRow,
        browsed: WorkspaceID?,
        in order: [WorkspaceID]
    ) -> WorkspaceID? {
        switch row {
        case .entry(let id):
            return order.contains(id) ? id : nil
        case .connection(let connectionId):
            let members = order.filter { $0.connectionId == connectionId }
            if let browsed, members.contains(browsed) { return browsed }
            return members.first
        }
    }

    // A drop above the tile at `row`. A connection's only tile moves the connection, landing only between connections;
    // one of several tiles moves only among its own connection's tiles. Nil for a drop that means neither.
    internal static func movingTile(_ id: WorkspaceID, aboveRow row: Int, in order: [WorkspaceID]) -> [WorkspaceID]? {
        let all = groups(order)
        guard let groupIndex = all.firstIndex(where: { $0.connectionId == id.connectionId }) else { return nil }
        var starts: [Int] = []
        var start = 0
        for group in all {
            starts.append(start)
            start += group.members.count
        }
        let group = all[groupIndex]
        guard group.showsMembers else {
            guard row == order.count || starts.contains(row) else { return nil }
            let target = row == order.count ? all.count : starts.firstIndex(of: row) ?? all.count
            return movingConnection(id.connectionId, toGroupIndex: target, in: order)
        }
        let first = starts[groupIndex]
        guard row >= first, row <= first + group.members.count else { return nil }
        return movingMember(id, toMemberIndex: row - first, in: order)
    }
}

//
//  DatabaseTreeTypeSelect.swift
//  TablePro
//

import AppKit

internal enum DatabaseTreeTypeSelect {
    private static let upArrowKeyCode: UInt16 = 126
    private static let downArrowKeyCode: UInt16 = 125

    internal static func isArrowNavigation(type: NSEvent.EventType, keyCode: UInt16) -> Bool {
        guard type == .keyDown || type == .keyUp else { return false }
        return keyCode == upArrowKeyCode || keyCode == downArrowKeyCode
    }

    internal static func isArrowNavigation(_ event: NSEvent) -> Bool {
        guard event.type == .keyDown || event.type == .keyUp else { return false }
        return isArrowNavigation(type: event.type, keyCode: event.keyCode)
    }

    internal static func isAutorepeatingArrowNavigation(_ event: NSEvent) -> Bool {
        guard isArrowNavigation(event), event.type == .keyDown else { return false }
        return event.isARepeat
    }

    internal static func matchString(
        for kind: DatabaseTreeNode.Kind,
        tableEntityName: String? = nil
    ) -> String? {
        switch kind {
        case .favoritesSection, .recentSection, .temporarySection, .foldersSection, .status, .objectKindSection,
             .redisKeysSection:
            return nil
        case .tableFolder(let ref):
            return ref.folder.name
        case .containerObjectKindSection(let group):
            return group.kind.title(tableEntityName: tableEntityName)
        case .favoriteTable(let ref), .recentTable(let ref), .temporaryTable(let ref), .table(let ref):
            return ref.table.name
        case .partition(let ref):
            return ref.partition.name
        case .database(let metadata):
            return metadata.name
        case .schema(_, let schema):
            return schema
        case .routine(let ref):
            return ref.routine.name
        case .trigger(let ref):
            return ref.trigger.name
        case .userType(let ref):
            return ref.type.name
        case .serverObject(let ref):
            return ref.object.name
        case .hierarchicalSchemaSection(let schema):
            return schema
        case .redisNode(let node):
            return node.displayName
        }
    }
}

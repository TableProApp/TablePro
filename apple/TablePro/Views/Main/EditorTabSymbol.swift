//
//  EditorTabSymbol.swift
//  TablePro
//

import Foundation

// One symbol per tab kind, shared by the tab bar and Recent Tabs so a tab looks the same in both.
internal enum EditorTabSymbol {
    internal static func name(for tab: QueryTab) -> String {
        switch tab.tabType {
        case .query:
            return "doc.text"
        case .table:
            return tab.tableContext.isView ? "eye" : "tablecells"
        case .createTable:
            return "tablecells.badge.ellipsis"
        case .erDiagram:
            return "point.3.connected.trianglepath.dotted"
        case .serverDashboard:
            return "speedometer"
        case .usersRoles:
            return "person.2"
        case .insights:
            return "chart.bar"
        case .tableHealth:
            return "stethoscope"
        case .objectSource:
            return "curlybraces.square"
        case .versionHistory:
            return "clock.arrow.circlepath"
        case .tableListing:
            return "list.bullet.rectangle"
        case .routineDebug:
            return "ladybug"
        case .liveMessages:
            return "dot.radiowaves.left.and.right"
        case .terminal:
            return "terminal"
        }
    }
}

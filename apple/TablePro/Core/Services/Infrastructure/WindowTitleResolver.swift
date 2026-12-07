//
//  WindowTitleResolver.swift
//  TablePro
//
//

import Foundation

// Title, subtitle and proxy icon are decided together: two callers each picking the connection name once titled a window
// "TablePro - TablePro".
struct ResolvedWindowTitle: Equatable {
    let title: String
    let subtitle: String
    let representedURL: URL?

    init(title: String, subtitle: String, representedURL: URL? = nil) {
        self.title = title
        self.subtitle = subtitle
        self.representedURL = representedURL
    }
}

@MainActor
enum WindowTitleResolver {
    static var fallbackTitle: String {
        String(localized: "SQL Query")
    }

    // A window that is not showing content names its connection, never a tab it stopped showing. Agent mode names the
    // conversation over the tabs. Wherever the title is not the connection, the subtitle names it and its database, so
    // the connection stays named with the rail hidden.
    static func resolveWindow(
        pane: ConnectionWindowPane,
        contentMode: ConnectionWorkspaceContentMode,
        agentSessionTitle: String?,
        connection: DatabaseConnection?,
        databaseName: String?,
        tab: QueryTab?,
        hasTabs: Bool,
        queryLanguageName: String?
    ) -> ResolvedWindowTitle {
        let connectionName = connection?.name ?? ""
        let location = subtitle(connectionName: connectionName, databaseName: databaseName)

        switch ConnectionWindowPaneResolver.detailMode(for: pane, contentMode: contentMode) {
        case .agent:
            return agentTitle(agentSessionTitle, subtitle: location)
        case .browse:
            break
        }

        guard pane == .content else {
            return connectionTitle(connectionName)
        }
        guard hasTabs, let connection else {
            return connectionTitle(connectionName)
        }

        let title = resolveTitle(tab: tab, connection: connection, queryLanguageName: queryLanguageName)
        return ResolvedWindowTitle(title: title, subtitle: location, representedURL: tab?.content.sourceFileURL)
    }

    // "Shop (local), main"; the connection alone where the engine has no database to name.
    static func subtitle(connectionName: String, databaseName: String?) -> String {
        guard !connectionName.isBlank else { return "" }
        guard let databaseName, !databaseName.isBlank else { return connectionName }
        return String(
            format: String(localized: "%1$@, %2$@", comment: "Window subtitle: a connection and its database"),
            connectionName,
            databaseName
        )
    }

    private static func connectionTitle(_ name: String) -> ResolvedWindowTitle {
        ResolvedWindowTitle(title: name.isBlank ? fallbackTitle : name, subtitle: "")
    }

    // A conversation is not a file, so no proxy icon, whatever file the tab behind it was opened from.
    private static func agentTitle(_ sessionTitle: String?, subtitle: String) -> ResolvedWindowTitle {
        guard let sessionTitle, !sessionTitle.isBlank else {
            return ResolvedWindowTitle(title: ConnectionWorkspaceContentMode.agent.localizedTitle, subtitle: subtitle)
        }
        return ResolvedWindowTitle(title: sessionTitle, subtitle: subtitle)
    }

    static func title(for tabType: TabType) -> String {
        resolveTitle(
            tabType: tabType,
            tableName: nil,
            schemaName: nil,
            explicitTitle: nil,
            sourceFileURL: nil,
            databaseType: nil,
            queryLanguageName: nil
        )
    }

    static func resolveTitle(
        payload: EditorTabPayload?,
        databaseType: DatabaseType?,
        queryLanguageName: String?
    ) -> String {
        resolveTitle(
            tabType: payload?.tabType,
            tableName: payload?.tableName,
            schemaName: payload?.schemaName,
            explicitTitle: payload?.tabTitle,
            sourceFileURL: payload?.sourceFileURL,
            databaseType: databaseType,
            queryLanguageName: queryLanguageName
        )
    }

    static func resolveTitle(
        tab: QueryTab?,
        connection: DatabaseConnection,
        queryLanguageName: String?
    ) -> String {
        resolveTitle(
            tabType: tab?.tabType,
            tableName: tab?.tableContext.tableName,
            schemaName: tab?.tableContext.schemaName,
            explicitTitle: tab?.title,
            sourceFileURL: tab?.content.sourceFileURL,
            databaseType: connection.type,
            queryLanguageName: queryLanguageName
        )
    }

    static func sanitizeTitle(previous: String, candidate: String) -> String {
        guard candidate.isBlank else { return candidate }
        return previous.isBlank ? fallbackTitle : previous
    }

    private static func resolveTitle(
        tabType: TabType?,
        tableName: String?,
        schemaName: String?,
        explicitTitle: String?,
        sourceFileURL: URL?,
        databaseType: DatabaseType?,
        queryLanguageName: String?
    ) -> String {
        if let fixedTitle = tabType?.fixedTitle {
            return fixedTitle
        }
        switch tabType {
        case .objectSource:
            // Falling through titled the window "SQL Query" under a tab reading "Procedure: public.f(date)".
            if let explicitTitle, !explicitTitle.isBlank {
                return explicitTitle
            }
            return String(localized: "Source")
        case .versionHistory:
            if let explicitTitle, !explicitTitle.isBlank {
                return explicitTitle
            }
            return QueryTabManager.versionHistoryFallbackTitle
        case .tableListing:
            if let explicitTitle, !explicitTitle.isBlank {
                return explicitTitle
            }
            return String(localized: "Tables")
        case .routineDebug:
            if let explicitTitle, !explicitTitle.isBlank {
                return explicitTitle
            }
            return String(localized: "Debug")
        case .liveMessages:
            if let explicitTitle, !explicitTitle.isBlank {
                return explicitTitle
            }
            return String(localized: "Live Messages")
        default:
            break
        }
        if tabType == .table, let tableName, !tableName.isBlank {
            guard let databaseType else { return tableName }
            return QueryTabManager.tabTitle(name: tableName, schema: schemaName, databaseType: databaseType)
        }
        if let explicitTitle, !explicitTitle.isBlank {
            return explicitTitle
        }
        if let sourceFileURL {
            return QueryTab.fileDisplayTitle(for: sourceFileURL)
        }
        if let queryLanguageName, !queryLanguageName.isBlank {
            return String(format: String(localized: "%@ Query"), queryLanguageName)
        }
        return fallbackTitle
    }
}

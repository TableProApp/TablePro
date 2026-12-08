//
//  MainContentCoordinator+DatabaseSearch.swift
//  TablePro
//

import Combine
import Foundation
import TableProPluginKit

// The Search navigator's session, and the requests to put the keyboard in its field. A field made by the request,
// when the navigator was not on screen, focuses as it appears; one already shown follows the count.
@MainActor
internal final class SearchNavigatorModel: ObservableObject {
    @Published internal var session: DatabaseSearchSession?
    // False for a search the user aimed at a database, from its sidebar row: that one stays put.
    internal var followsBrowsedDatabase = true
    @Published internal private(set) var focusRequest = 0
    private var handledFocusRequest = 0

    internal var hasUnhandledFocusRequest: Bool {
        focusRequest != handledFocusRequest
    }

    internal func requestFocus() {
        focusRequest += 1
    }

    internal func markFocusHandled() {
        handledFocusRequest = focusRequest
    }
}

@MainActor
extension MainContentCoordinator {
    var canSearchDatabase: Bool {
        DatabaseSearchEligibility.supportsSearch(connection.type)
    }

    // The database and schema travel with the request: the sidebar row the user right-clicked can be
    // a database the session is not browsing.
    func openDatabaseSearch(database: String?, schema: String?) {
        let launch = DatabaseSearchLaunchRequest(
            database: database?.nilIfEmpty ?? browseDatabaseName,
            schema: schema?.nilIfEmpty
        )
        _ = databaseSearchSession(for: launch, followsBrowsedDatabase: database?.nilIfEmpty == nil && schema == nil)
        splitViewController?.revealNavigator(.search)
        searchNavigator.requestFocus()
    }

    // What the navigator shows: the last search, or a new one over the database the window browses. An idle search
    // left on another database follows the window, unless the user aimed it there; one with a value stays until the
    // user starts over.
    func searchNavigatorSession() -> DatabaseSearchSession {
        let current = DatabaseSearchLaunchRequest(database: browseDatabaseName, schema: nil)
        if let session = databaseSearchSession {
            let isIdle = session.step == .configuring && session.options.trimmedTerm.isEmpty
            guard isIdle, searchNavigator.followsBrowsedDatabase, session.launch.database != current.database else {
                return session
            }
        }
        return databaseSearchSession(for: current, followsBrowsedDatabase: true)
    }

    func databaseSearchSession(
        for launch: DatabaseSearchLaunchRequest,
        followsBrowsedDatabase: Bool
    ) -> DatabaseSearchSession {
        searchNavigator.followsBrowsedDatabase = followsBrowsedDatabase
        if let existing = databaseSearchSession, existing.launch == launch {
            return existing
        }
        let previous = databaseSearchSession
        previous?.stop()
        let endpoint = DatabaseEndpoint.from(connection: connection, database: launch.database, schema: launch.schema)
        let dialect = try? resolveSQLDialect(for: connection.type)
        let session = DatabaseSearchSession(
            launch: launch,
            scopeDescription: endpoint.qualifiedDescription,
            caseMatching: .engine(dialect?.caseSensitivityStyle ?? .unsupported),
            reader: DatabaseSearchLiveReader(connection: connection, database: launch.database)
        )
        // A scoped launch from the sidebar keeps the value and options already typed.
        if let previous {
            session.options = previous.options
        }
        databaseSearchSession = session
        return session
    }

    // The results stay in the navigator, so opening one leaves the search and its other matches where they are.
    func openDatabaseSearchResult(_ result: DatabaseSearchTableResult, in session: DatabaseSearchSession) {
        guard let match = result.match else { return }
        openTabInNewWindow(makeDatabaseSearchResultPayload(
            target: result.target,
            match: match,
            database: session.launch.database
        ))
    }

    // Always a tab of its own: reusing an open tab of the table would write over the filters applied there.
    func makeDatabaseSearchResultPayload(
        target: DatabaseSearchTarget,
        match: DatabaseSearchMatch,
        database: String
    ) -> EditorTabPayload {
        EditorTabPayload(
            connectionId: connection.id,
            tabType: .table,
            tableName: target.name,
            databaseName: database,
            schemaName: target.schema,
            isView: false,
            forcesNewTab: true,
            initialFilterState: match.filterState
        )
    }
}

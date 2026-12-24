import Foundation
import TableProUIModels

/// What the caller wants done with a query it already has.
internal enum QueryOpenIntent {
    /// An empty query tab in front takes the query, so opening one never leaves a blank tab behind.
    case openInNewTab
    case runInNewTab
}

extension MainContentCoordinator {
    /// The one route for "put this recorded SQL into an editor".
    ///
    /// The history drawer can list entries from connections this window does not host, so the
    /// connection that owns the query is named rather than assumed to be this one. A foreign query
    /// goes to its own connection's window, where the payload waits for a session if that
    /// connection is not open yet, instead of running against whatever is in front of the user.
    ///
    /// An empty `databaseName` means "wherever this connection is pointing", which is what a
    /// connection opened without a default database records; passing it through as a name would
    /// match no tab and open a second one. Running is refused while a confirmation is already up,
    /// because the gate would drop the dispatch and leave a tab whose query never ran.
    func openQuery(
        _ query: String,
        on owningConnectionId: UUID,
        databaseName: String?,
        intent: QueryOpenIntent
    ) {
        guard !query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return }

        let targetDatabase = (databaseName?.isEmpty ?? true) ? nil : databaseName

        guard owningConnectionId == connectionId else {
            routeToOwningConnection(query, connectionId: owningConnectionId, databaseName: targetDatabase)
            return
        }

        switch intent {
        case .openInNewTab:
            if fillEmptyFrontTab(with: query, databaseName: targetDatabase) { return }
        case .runInNewTab:
            guard !isShowingSafeModePrompt else { return }
        }

        tabManager.addTab(
            initialQuery: query,
            databaseName: targetDatabase ?? browseDatabaseName,
            claimFocus: true
        )
        guard intent == .runInNewTab, let tabId = tabManager.selectedTabId else { return }
        runAllStatements(onTab: tabId, extraCapabilities: .confirmsWrites)
    }

    private func fillEmptyFrontTab(with query: String, databaseName: String?) -> Bool {
        guard let frontTabId = tabManager.selectedTabId else { return false }
        // On a large document the tab's text trails the editor, and text just typed is not empty.
        flushEditorText(forTab: frontTabId)
        guard isSelectedQueryTabEmpty, let tab = tabManager.selectedTab else { return false }
        if let databaseName, tab.tableContext.resolvedDatabaseName(browsing: browseDatabaseName) != databaseName {
            return false
        }
        loadQueryIntoEditor(query, databaseName: databaseName)
        tabManager.pendingFocusTabId = frontTabId
        return true
    }

    /// Deleting a connection deletes its query history with it, so an id that resolves to nothing
    /// means the two stores disagree. Say so, rather than opening a window onto a connection that
    /// is no longer there.
    private func routeToOwningConnection(_ query: String, connectionId owner: UUID, databaseName: String?) {
        guard connectionExists(owner) else {
            presentError(
                ErrorPresentation(
                    title: String(localized: "Couldn't Open the Query"),
                    message: String(localized: "The connection this query was recorded against no longer exists.")
                ),
                contentWindow
            )
            return
        }

        openTabInNewWindow(
            EditorTabPayload(
                connectionId: owner,
                tabType: .query,
                databaseName: databaseName,
                initialQuery: query
            )
        )
    }
}

import Foundation
import TableProFFI
import TableProPluginKit

extension MainContentCoordinator {
    // The client that runs the selected query tab's text as a file, read with no I/O as the menu's own offer is. It opens
    // the tab's database, which the window may have moved on from.
    func runFileOffer() -> TerminalCLIRegistry.Client? {
        guard let tab = tabManager.selectedTab, tab.tabType == .query,
              let session = services.databaseManager.session(for: connectionId),
              let entry = TerminalCLIRegistry.entry(for: session), TerminalCLIRegistry.runsFiles(entry.engine)
        else { return nil }
        return terminalClientOffer(database: scope(for: tab)?.database.nilIfEmpty)
    }

    // Redis's client runs no file, so its menu has no item for one.
    var clientTakesNoFile: Bool {
        guard let session = services.databaseManager.session(for: connectionId),
              let entry = TerminalCLIRegistry.entry(for: session)
        else { return false }
        return !TerminalCLIRegistry.runsFiles(entry.engine)
    }

    func canRunFileInClient() -> Bool {
        tabManager.selectedTab?.hasQueryText == true && runFileOffer() != nil
    }

    // The whole text, as Run All reads it, never the selection.
    func runFileInClient() {
        guard let tabId = tabManager.selectedTab?.id, canRunFileInClient() else { return }
        flushEditorText(forTab: tabId)
        guard let tab = tabManager.selectedTab, tab.id == tabId, tab.hasQueryText,
              let session = services.databaseManager.session(for: connectionId)
        else { return }
        let type = (session.effectiveConnection ?? session.connection).type
        let scope = scope(for: tab)
        openTerminalClient(
            database: scope?.database.nilIfEmpty,
            script: TerminalCLIRegistry.script(tab.content.query, for: type, schema: scope?.schema)
        )
    }
}

extension TerminalCLIRegistry {
    // The target names the database; PostgreSQL's and Oracle's clients also move to the tab's schema.
    static func script(_ sql: String, for type: DatabaseType, schema: String?) -> TerminalCliScript {
        TerminalCliScript(
            sql: SQLScriptText(databaseType: type).clientFile(sql),
            database: nil,
            schema: schema?.nilIfEmpty
        )
    }
}

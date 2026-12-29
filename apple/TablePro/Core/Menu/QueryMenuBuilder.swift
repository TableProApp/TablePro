//
//  QueryMenuBuilder.swift
//  TablePro
//

import AppKit

@MainActor
enum QueryMenuBuilder {
    static let identifier = NSUserInterfaceItemIdentifier("menu.query")
    static let explainVariantsIdentifier = NSUserInterfaceItemIdentifier("menu.query.explainWith")
    static let runFileIdentifier = NSUserInterfaceItemIdentifier("menu.query.runFileInClient")
    private static let explainVariantDelegate = ExplainVariantMenuDelegate()
    // Retained for the app's lifetime: `NSMenu.delegate` is unowned.
    private static let conversationHistoryDelegate = ConversationHistoryMenuDelegate()
    private static let savedQueryDelegate = SavedQueryMenuDelegate()

    static func build(keyboard: KeyboardSettings, modules: Set<AppModule>) -> NSMenuItem {
        let item = MenuItemFactory.menu(String(localized: "Query"), items: [
            MenuItemFactory.item(.executeQuery, action: #selector(MainSplitViewController.executeQuery(_:)), keyboard: keyboard),
            MenuItemFactory.item(
                .executeAllStatements,
                action: #selector(MainSplitViewController.executeAllStatements(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                .executeQueryWithoutLimit,
                action: #selector(MainSplitViewController.executeQueryWithoutLimit(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(.fetchAllRows, action: #selector(MainSplitViewController.fetchAllRows(_:)), keyboard: keyboard),
            MenuItemFactory.item(.cancelQuery, action: #selector(MainSplitViewController.cancelQuery(_:)), keyboard: keyboard),
            MenuItemFactory.item(
                .toggleQueryParameters,
                action: #selector(MainSplitViewController.toggleQueryParameters(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.separator,
            // Unbound: destructive and infrequent.
            MenuItemFactory.item(
                String(localized: "Clear Query"),
                action: #selector(MainSplitViewController.clearQuery(_:))
            ),
            MenuItemFactory.separator,
            MenuItemFactory.item(.explainQuery, action: #selector(MainSplitViewController.explainQuery(_:)), keyboard: keyboard),
            explainVariantsSubmenu(),
            MenuItemFactory.item(.formatQuery, action: #selector(MainSplitViewController.formatQuery(_:)), keyboard: keyboard),
            MenuItemFactory.item(
                .removeInvisibleCharacters,
                action: #selector(MainSplitViewController.removeInvisibleCharacters(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.separator,
            MenuItemFactory.item(
                .previousStatement,
                action: #selector(MainSplitViewController.goToPreviousStatement(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                .nextStatement,
                action: #selector(MainSplitViewController.goToNextStatement(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                .runStatementAndAdvance,
                action: #selector(MainSplitViewController.runStatementAndAdvance(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.separator,
            codeFoldingSubmenu(keyboard: keyboard),
            MenuItemFactory.separator,
            MenuItemFactory.item(
                .saveAsFavorite,
                action: #selector(MainSplitViewController.saveAsFavorite(_:)),
                keyboard: keyboard
            ),
            savedQuerySubmenu(),
            MenuItemFactory.separator,
            resultsSubmenu(keyboard: keyboard),
            MenuItemFactory.separator,
            assistantSubmenu(keyboard: keyboard)
        ])
        item.identifier = identifier
        if let menu = item.submenu {
            applyModules(modules, to: menu)
        }
        return item
    }

    // Run File in <client> closes the run commands, titled at validation from the registry's closed set, and exists only
    // while the Terminal module is on.
    static func applyModules(_ modules: Set<AppModule>, to menu: NSMenu) {
        let existing = menu.items.first { $0.identifier == runFileIdentifier }
        switch (modules.contains(.terminal), existing) {
        case (true, nil):
            let anchor = menu.items.firstIndex { $0.action == #selector(MainSplitViewController.executeQueryWithoutLimit(_:)) }
            let item = MenuItemFactory.item(
                TerminalCLIRegistry.runFileTitle(for: nil),
                action: #selector(MainSplitViewController.runFileInTerminalClient(_:))
            )
            item.identifier = runFileIdentifier
            menu.insertItem(item, at: anchor.map { $0 + 1 } ?? menu.items.count)
        case (false, let item?):
            menu.removeItem(item)
        default:
            return
        }
    }

    private static func codeFoldingSubmenu(keyboard: KeyboardSettings) -> NSMenuItem {
        MenuItemFactory.submenu(String(localized: "Code Folding"), items: [
            MenuItemFactory.item(.toggleFold, action: #selector(MainSplitViewController.toggleFold(_:)), keyboard: keyboard),
            MenuItemFactory.item(.foldAll, action: #selector(MainSplitViewController.foldAll(_:)), keyboard: keyboard),
            MenuItemFactory.item(.unfoldAll, action: #selector(MainSplitViewController.unfoldAll(_:)), keyboard: keyboard)
        ])
    }

    // Always listed: the menu bar dims what it cannot run and hides nothing. Explain Query runs the first plan.
    private static func explainVariantsSubmenu() -> NSMenuItem {
        let container = MenuItemFactory.submenu(String(localized: "Explain With"), items: [])
        container.identifier = explainVariantsIdentifier
        container.submenu?.delegate = explainVariantDelegate
        return container
    }

    // Filled when it opens, since the teams to move to change.
    private static func savedQuerySubmenu() -> NSMenuItem {
        let container = MenuItemFactory.submenu(String(localized: "Saved Query"), items: [])
        container.submenu?.delegate = savedQueryDelegate
        return container
    }

    private static func resultsSubmenu(keyboard: KeyboardSettings) -> NSMenuItem {
        MenuItemFactory.submenu(String(localized: "Results"), items: [
            MenuItemFactory.item(
                .previousResultTab,
                action: #selector(MainSplitViewController.showPreviousResult(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                .nextResultTab,
                action: #selector(MainSplitViewController.showNextResult(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(.pinResultTab, action: #selector(MainSplitViewController.pinResult(_:)), keyboard: keyboard),
            MenuItemFactory.item(
                String(localized: "Compare Result With…"),
                action: #selector(MainSplitViewController.compareResult(_:))
            ),
            MenuItemFactory.item(
                .closeResultTab,
                action: #selector(MainSplitViewController.closeResultTab(_:)),
                keyboard: keyboard
            ),
            // Unbound: destructive and infrequent.
            MenuItemFactory.item(
                String(localized: "Close All Results"),
                action: #selector(MainSplitViewController.clearResults(_:))
            )
        ])
    }

    private static func assistantSubmenu(keyboard: KeyboardSettings) -> NSMenuItem {
        MenuItemFactory.submenu(String(localized: "Assistant"), items: [
            MenuItemFactory.item(
                .newAIConversation,
                action: #selector(MainSplitViewController.newAIConversation(_:)),
                keyboard: keyboard
            ),
            conversationHistorySubmenu(),
            MenuItemFactory.item(
                String(localized: "Delete Conversation…"),
                action: #selector(MainSplitViewController.deleteAIConversation(_:))
            ),
            MenuItemFactory.item(
                String(localized: "Clear Recents…"),
                action: #selector(MainSplitViewController.clearAIConversations(_:))
            ),
            MenuItemFactory.separator,
            MenuItemFactory.item(
                .aiReviewQuery,
                action: #selector(MainSplitViewController.reviewQueryWithAI(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                .aiExplainQuery,
                action: #selector(MainSplitViewController.explainQueryWithAI(_:)),
                keyboard: keyboard
            ),
            MenuItemFactory.item(
                .aiOptimizeQuery,
                action: #selector(MainSplitViewController.optimizeQueryWithAI(_:)),
                keyboard: keyboard
            )
        ])
    }

    // Filled when it opens, since the set changes with every reply.
    private static func conversationHistorySubmenu() -> NSMenuItem {
        let container = MenuItemFactory.submenu(String(localized: "Conversation History"), items: [])
        container.submenu?.delegate = conversationHistoryDelegate
        return container
    }
}

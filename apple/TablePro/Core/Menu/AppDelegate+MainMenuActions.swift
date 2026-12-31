import AppKit
import TableProFFI
import TableProHTTP

/// Commands that belong to the app rather than to any one window. They sit on the
/// app delegate because it is the last link in the responder chain, so they stay
/// reachable with no window open at all.
extension AppDelegate: NSMenuItemValidation {
    @objc func showAboutPanel(_ sender: Any?) {
        NSApplication.shared.orderFrontStandardAboutPanel(options: [.credits: AboutPanelCredits.attributedString()])
    }

    @objc func showSupport(_ sender: Any?) {
        SupportWindowController.present(from: .support)
    }

    @objc func showSetupGuide(_ sender: Any?) {
        SetupGuidePresenter.shared.presentFromMenu()
    }

    @objc func showKeyboardShortcuts(_ sender: Any?) {
        WindowOpener.shared.openSettings(tab: .keyboard)
    }

    @objc func checkForUpdates(_ sender: Any?) {
        UpdateCenter.shared.performPrimaryAction()
    }

    @objc func manageSharedLinks(_ sender: Any?) {
        guard ShareAvailability.isAvailable else { return }
        _ = WebPageOpener.open(AccountServices.shared.portal.portalSharedLinks, scope: .httpsOrLoopbackHTTP)
    }

    // The sender names its team in `representedObject`. Conflicts open in the welcome window, which every window reaches.
    @objc func publishSavedQueriesToTeam(_ sender: NSMenuItem) {
        guard let teamID = sender.representedObject as? String else { return }
        TeamLibrarySavedQueriesPublishing.publish(to: teamID) {
            WelcomeRouter.shared.route(.resolveTeamLibraryConflicts)
        }
    }

    @objc func openMCPActivity(_ sender: Any?) {
        WindowOpener.shared.openIntegrationsActivity()
    }

    @objc func openSettings(_ sender: Any?) {
        WindowOpener.shared.openSettings()
    }

    @objc func newConnection(_ sender: Any?) {
        WindowOpener.shared.openConnectionForm()
    }

    @objc func manageConnections(_ sender: Any?) {
        WindowOpener.shared.openWelcome()
    }

    /// A database file, a connection share and a plugin all open without a live connection, so
    /// this belongs to the app and not to an editor window that may not exist.
    @objc func openFile(_ sender: Any?) {
        Task { @MainActor in
            guard let urls = await FileOpenPanel.present() else { return }
            for url in urls {
                guard case .some(.success(let intent)) = URLClassifier.classify(url) else { continue }
                await LaunchIntentRouter.shared.route(intent)
            }
        }
    }

    @objc func compareAndSyncDatabases(_ sender: Any?) {
        CompareSyncLauncher.open()
    }

    @objc func reopenClosedTab(_ sender: Any?) {
        RecentlyClosedTabReopener.reopenMostRecent()
    }

    @objc func exportConnections(_ sender: Any?) {
        WelcomeRouter.shared.route(.exportConnections)
    }

    @objc func importConnections(_ sender: Any?) {
        WelcomeRouter.shared.route(.importConnections)
    }

    @objc func importFromURL(_ sender: Any?) {
        WelcomeRouter.shared.route(.importFromURL)
    }

    @objc func importFromOtherApp(_ sender: Any?) {
        WelcomeRouter.shared.route(.importFromApp)
    }

    @objc func importFromAWS(_ sender: Any?) {
        WelcomeRouter.shared.route(.importFromAWS)
    }

    @objc func openProjectFolder(_ sender: Any?) {
        WelcomeRouter.shared.route(.openProjectFolder)
    }

    // The sender names its project in `representedObject`; All Connections carries none.
    @objc func selectConnectionProject(_ sender: NSMenuItem) {
        ConnectionScope.shared.setActiveProject(sender.representedObject as? UUID)
    }

    @objc func newConnectionProject(_ sender: Any?) {
        WelcomeRouter.shared.route(.newProject)
    }

    @objc func manageConnectionProjects(_ sender: Any?) {
        WelcomeRouter.shared.route(.manageProjects)
    }

    @objc func newVault(_ sender: Any?) {
        VaultSettings.requestNewVault()
    }

    @objc func openVaultSettings(_ sender: NSMenuItem) {
        guard let target = sender.representedObject as? VaultMenuTarget else { return }
        VaultSettings.open(vault: target.id, name: target.name, teamID: target.teamID)
    }

    @objc func openSampleDatabase(_ sender: Any?) {
        SampleDatabaseLauncher.open()
    }

    @objc func openGettingStarted(_ sender: Any?) {
        open(MainMenuLink.gettingStarted)
    }

    @objc func openDocumentation(_ sender: Any?) {
        open(MainMenuLink.documentation)
    }

    @objc func openChangelog(_ sender: Any?) {
        WhatsNewWindowController.present()
    }

    @objc func reportAnIssue(_ sender: Any?) {
        open(MainMenuLink.issues)
    }

    private func open(_ address: String) {
        guard let url = URL(string: address) else { return }
        NSWorkspace.shared.open(url)
    }

    /// The last stop for Control-Tab, reached from a window with no editor tabs of its own, a CSV
    /// document above all, whose windows always join one tab group. There the chord switches the
    /// window's tabs, as AppKit's own item would have.
    @objc func switchToRecentTab(_ sender: Any?) {
        NSApp.keyWindow?.selectNextTab(sender)
    }

    @objc func switchToLeastRecentTab(_ sender: Any?) {
        NSApp.keyWindow?.selectPreviousTab(sender)
    }

    public func validateMenuItem(_ menuItem: NSMenuItem) -> Bool {
        switch menuItem.action {
        case #selector(switchToRecentTab(_:)), #selector(switchToLeastRecentTab(_:)):
            return (NSApp.keyWindow?.tabbedWindows?.count ?? 0) > 1
        case #selector(checkForUpdates(_:)):
            // The pending state reaches this title only through menu validation.
            menuItem.title = UpdateCenter.shared.status.menuTitle
            return UpdateCenter.shared.isPrimaryActionEnabled
        case #selector(reopenClosedTab(_:)):
            return !RecentlyClosedTabStore.shared.entries.isEmpty
        case #selector(manageSharedLinks(_:)):
            return ShareAvailability.isAvailable
        default:
            return true
        }
    }
}

enum MainMenuLink {
    static let changelog = "https://docs.tablepro.app/changelog"
    static let website = "https://tablepro.app"
    static let documentation = "https://docs.tablepro.app"
    static let gettingStarted = "https://docs.tablepro.app/quickstart"
    static let repository = "https://github.com/TableProApp/TablePro"
    static let issues = "https://github.com/TableProApp/TablePro/issues"
    // The About panel opens its links through NSWorkspace, so the in-app window is reached through the URL scheme.
    static let acknowledgements = "tablepro://acknowledgements"
}

enum AboutPanelCredits {
    static func attributedString() -> NSAttributedString {
        let style: [NSAttributedString.Key: Any] = [
            .font: NSFont.preferredFont(forTextStyle: .subheadline),
            .foregroundColor: NSColor.secondaryLabelColor
        ]
        let credits = NSMutableAttributedString()
        // Two lines, so the panel's width never wraps a separator to the start of a line.
        let lines: [[(String, String)]] = [
            [
                (String(localized: "Website"), MainMenuLink.website),
                ("GitHub", MainMenuLink.repository),
                (String(localized: "Documentation"), MainMenuLink.documentation)
            ],
            [
                (String(localized: "Sponsor"), SupportLinks.sponsors(.about).absoluteString),
                (String(localized: "Acknowledgements"), MainMenuLink.acknowledgements)
            ]
        ]
        for (lineIndex, links) in lines.enumerated() {
            if lineIndex > 0 {
                credits.append(NSAttributedString(string: "\n", attributes: style))
            }
            for (index, link) in links.enumerated() {
                if index > 0 {
                    credits.append(NSAttributedString(string: "  |  ", attributes: style))
                }
                let attributed = NSMutableAttributedString(string: link.0, attributes: style)
                if let url = URL(string: link.1) {
                    attributed.addAttribute(.link, value: url, range: NSRange(location: 0, length: attributed.length))
                }
                credits.append(attributed)
            }
        }
        let centered = NSMutableParagraphStyle()
        centered.alignment = .center
        credits.addAttribute(.paragraphStyle, value: centered, range: NSRange(location: 0, length: credits.length))
        return credits
    }
}

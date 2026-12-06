//
//  MainSplitViewController+ViewMenuActions.swift
//  TablePro
//

import AppKit

extension MainSplitViewController {
    @objc func toggleWorkspaceRail(_ sender: Any?) {
        toggleWorkspaceRail()
    }

    // AppKit's own selector: View already owning it keeps AppKit from adding a second Show Tab Bar,
    // and in a data file window `NSWindow` answers it for that window's tabs.
    @objc func toggleTabBar(_ sender: Any?) {
        toggleTabBar()
    }

    /// Switching which connection the window shows is the window's own business, so it acts on the
    /// registry directly the way `toggleWorkspaceRail(_:)` already does. Routing it through the
    /// selected connection's `commandActions` made it a no-op exactly when it was needed: that
    /// connection losing its session is what leaves the others unreachable.
    @objc func showPreviousWorkspace(_ sender: Any?) {
        activateWorkspace(offsetBy: -1)
    }

    @objc func showNextWorkspace(_ sender: Any?) {
        activateWorkspace(offsetBy: 1)
    }

    /// Both routes to a mode, View > Mode and the Actions pull-down, send a menu item that names
    /// its mode in `representedObject`. An item without one does nothing.
    @objc func setContentModeFromMenu(_ sender: Any?) {
        guard let raw = (sender as? NSMenuItem)?.representedObject as? String,
              let mode = ConnectionWorkspaceContentMode(rawValue: raw) else { return }
        setContentMode(mode)
    }

    @objc func toggleContentModeFromMenu(_ sender: Any?) {
        toggleContentMode(sender)
    }

    @objc func setResultView(_ sender: Any?) {
        guard let raw = (sender as? NSMenuItem)?.representedObject as? String,
              let mode = ResultsViewMode(rawValue: raw) else { return }
        commandActions?.setResultsViewMode(mode)
    }

    /// The sidebar belongs to the window, so these act on it directly rather than through the
    /// selected connection's actions, matching `toggleWorkspaceRail(_:)`. They reveal rather than
    /// toggle: Show Tables invoked while tables are showing has to leave them showing.
    @objc func showTablesSidebarTab(_ sender: Any?) {
        revealSidebarTab(.tables)
    }

    @objc func showFavoritesSidebarTab(_ sender: Any?) {
        revealSidebarTab(.favorites)
    }

    @objc func useFlatSidebarLayout(_ sender: Any?) {
        commandActions?.setSidebarLayout(.flat)
    }

    @objc func useTreeSidebarLayout(_ sender: Any?) {
        commandActions?.setSidebarLayout(.tree)
    }

    @objc func focusConnections(_ sender: Any?) {
        focusConnectionsRail()
    }

    @objc func focusSidebarFilter(_ sender: Any?) {
        commandActions?.focusSidebarSearch()
    }

    @objc func focusObjectList(_ sender: Any?) {
        focusSidebarObjectList()
    }

    @objc func focusEditor(_ sender: Any?) {
        focusQueryEditor()
    }

    @objc func focusResults(_ sender: Any?) {
        focusResultGrid()
    }

    @objc func focusInspector(_ sender: Any?) {
        focusInspectorPane()
    }

    @objc func focusAssistant(_ sender: Any?) {
        focusAssistantPane()
    }

    @objc func filterDatabases(_ sender: Any?) {
        presentDatabaseFilter()
    }

    @objc func showAllDatabases(_ sender: Any?) {
        clearDatabaseFilter()
    }

    @objc func filterSchemas(_ sender: Any?) {
        presentSchemaFilter()
    }

    @objc func showAllSchemas(_ sender: Any?) {
        clearSchemaFilter()
    }

    @objc func toggleFilterBar(_ sender: Any?) {
        commandActions?.toggleFilterPanel()
    }

    @objc func showHighlightRules(_ sender: Any?) {
        commandActions?.showHighlightRules()
    }

    @objc func toggleWrapText(_ sender: Any?) {
        commandActions?.toggleWrapText()
    }

    @objc func toggleQueryHistory(_ sender: Any?) {
        commandActions?.toggleHistoryPanel()
    }

    @objc func toggleResults(_ sender: Any?) {
        commandActions?.toggleResults()
    }

    @objc func navigateBack(_ sender: Any?) {
        commandActions?.navigateBack()
    }

    @objc func navigateForward(_ sender: Any?) {
        commandActions?.navigateForward()
    }

    @objc func showPreviousResult(_ sender: Any?) {
        commandActions?.previousResultTab()
    }

    @objc func showNextResult(_ sender: Any?) {
        commandActions?.nextResultTab()
    }

    @objc func pinResult(_ sender: Any?) {
        commandActions?.pinResultTab()
    }

    @objc func compareResult(_ sender: Any?) {
        commandActions?.compareResult()
    }

    @objc func closeResultTab(_ sender: Any?) {
        commandActions?.closeResultTab()
    }
}

// The window's answer when nothing nearer the focus zooms: a focused diagram or data grid claims these
// first, so this is what Zoom In means everywhere else.
extension MainSplitViewController: ZoomCommandResponding {
    @objc func zoomIn(_ sender: Any?) {
        FontSizeZoom.editor.zoom(by: 1)
    }

    @objc func zoomOut(_ sender: Any?) {
        FontSizeZoom.editor.zoom(by: -1)
    }
}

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

    // Acts on the registry, not `commandActions`: the selected connection losing its session is when this is needed.
    @objc func showPreviousWorkspace(_ sender: Any?) {
        activateWorkspace(offsetBy: -1)
    }

    @objc func showNextWorkspace(_ sender: Any?) {
        activateWorkspace(offsetBy: 1)
    }

    @objc func setResultView(_ sender: Any?) {
        guard let raw = (sender as? NSMenuItem)?.representedObject as? String,
              let mode = ResultsViewMode(rawValue: raw) else { return }
        commandActions?.setResultsViewMode(mode)
    }

    // The sidebar is the window's, so these act on it directly; they reveal rather than toggle.
    @objc func showObjectsNavigator(_ sender: Any?) {
        revealNavigator(.objects)
    }

    @objc func showQueriesNavigator(_ sender: Any?) {
        revealNavigator(.queries)
    }

    @objc func showHistoryNavigator(_ sender: Any?) {
        revealNavigator(.history)
    }

    @objc func showSearchNavigator(_ sender: Any?) {
        revealNavigator(.search)
    }

    @objc func toggleShowAllContainers(_ sender: Any?) {
        commandActions?.toggleShowAllContainers()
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

    @objc func toggleTableDDLAccess(_ sender: Any?) {
        TableDDLAccessPreference.toggle()
    }

    @objc func setChangesLayout(_ sender: Any?) {
        guard let raw = (sender as? NSMenuItem)?.representedObject as? String,
              let layout = TextDiffLayout(rawValue: raw) else { return }
        AppStorageEnvironment.shared.defaults.set(layout.rawValue, forKey: TextDiffLayout.preferenceKey)
    }

    // Command-Y, Safari's History key, reveals the History navigator beside its Control-Command-3.
    @objc func showQueryHistory(_ sender: Any?) {
        revealNavigator(.history)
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

extension MainSplitViewController {
    // Nil off a connected window, so View > Columns never lists another result's columns.
    var resultColumnMenuState: ResultColumnMenuState? {
        guard isConnected else { return nil }
        return commandActions?.resultColumnMenuState
    }

    @objc func toggleResultColumn(_ sender: Any?) {
        guard let name = (sender as? NSMenuItem)?.representedObject as? String else { return }
        commandActions?.toggleResultColumn(name)
    }

    @objc func showAllResultColumns(_ sender: Any?) {
        commandActions?.showAllResultColumns()
    }

    @objc func hideAllResultColumns(_ sender: Any?) {
        commandActions?.hideAllResultColumns()
    }

    @objc func resetResultColumns(_ sender: Any?) {
        commandActions?.resetResultColumns()
    }
}

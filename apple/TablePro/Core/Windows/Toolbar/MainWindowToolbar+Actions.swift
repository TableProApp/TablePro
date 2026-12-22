//
//  MainWindowToolbar+Actions.swift
//  TablePro
//

import AppKit
import Combine
import TableProFFI
import TableProPluginKit

extension MainWindowToolbar {
    // The main window's standing link, under the code the site counted when it sat in the sidebar.
    @objc func performShowSupport(_ sender: Any?) {
        SupportWindowController.present(from: .sidebar)
    }

    @objc func performRun(_ sender: Any?) {
        coordinator?.commandActions?.runQuery()
    }

    @objc func performStop(_ sender: Any?) {
        coordinator?.commandActions?.cancelCurrentQuery()
    }

    @objc func performNavigateBack(_ sender: Any?) {
        coordinator?.commandActions?.navigateBack()
    }

    @objc func performNavigateForward(_ sender: Any?) {
        coordinator?.commandActions?.navigateForward()
    }

    @objc func performRefresh(_ sender: Any?) {
        coordinator?.commandActions?.refresh()
    }

    @objc func performSaveChanges(_ sender: Any?) {
        coordinator?.commandActions?.saveChanges()
    }

    @objc func performOpenQuickSwitcher(_ sender: Any?) {
        coordinator?.commandActions?.openQuickSwitcher()
    }

    @objc func performAddRow(_ sender: Any?) {
        NSApp.sendAction(#selector(MainSplitViewController.addRow(_:)), to: nil, from: nil)
    }

    @objc func performRestorePreviousValues(_ sender: Any?) {
        NSApp.sendAction(#selector(MainSplitViewController.restorePreviousValues(_:)), to: nil, from: nil)
    }

    @objc func performNewTab(_ sender: Any?) {
        NSApp.sendAction(#selector(MainSplitViewController.newEditorTab(_:)), to: nil, from: nil)
    }

    @objc func performPreviewSQL(_ sender: Any?) {
        coordinator?.commandActions?.previewSQL()
    }

    @objc func performToggleResults(_ sender: Any?) {
        coordinator?.commandActions?.toggleResults()
    }

    @objc func performToggleFilters(_ sender: Any?) {
        coordinator?.commandActions?.toggleFilterPanel()
    }

    @objc func performExport(_ sender: Any?) {
        coordinator?.commandActions?.exportTables()
    }

    @objc func performDebugContinue(_ sender: Any?) {
        coordinator?.frontRoutineDebugController?.perform(.continueExecution)
    }

    @objc func performDebugStepOver(_ sender: Any?) {
        coordinator?.frontRoutineDebugController?.perform(.stepOver)
    }

    @objc func performDebugStepInto(_ sender: Any?) {
        coordinator?.frontRoutineDebugController?.perform(.stepInto)
    }

    @objc func performDebugStepOut(_ sender: Any?) {
        coordinator?.frontRoutineDebugController?.perform(.stepOut)
    }

    @objc func performDebugStop(_ sender: Any?) {
        coordinator?.frontRoutineDebugController?.stop()
    }

    // macOS 13 only; a toolbar item's explicit target has to respond to its own selector to validate.
    @objc func forwardToggleInspector(_ sender: Any?) {
        host?.toggleInspector(sender)
    }
}

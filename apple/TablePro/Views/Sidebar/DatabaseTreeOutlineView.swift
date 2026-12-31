//
//  DatabaseTreeOutlineView.swift
//  TablePro
//

import AppKit
import Combine
import SwiftUI
import TableProPluginKit

struct DatabaseTreeOutlineView: NSViewRepresentable {
    @Environment(\.sidebarRowSize) private var systemRowSize

    let connectionId: UUID
    let databaseType: DatabaseType
    let coordinator: MainContentCoordinator?
    let windowState: WindowSidebarState
    let sidebarState: SharedSidebarState
    let viewModel: SidebarViewModel
    let pendingTruncates: Set<DatabaseTreeTableRef>
    let pendingDeletes: Set<DatabaseTreeTableRef>
    let searchText: String
    let isConnected: Bool
    let activeDatabase: String?
    let activeSchema: String?
    let selectedTables: Set<DatabaseTreeTableRef>
    let showsRowCounts: Bool
    let showSystemContainers: Bool
    let showsPartitions: Bool
    let rowSizePreference: SidebarRowSizePreference

    var resolvedRowSize: SidebarRowSize {
        SidebarRowSizeResolver.resolve(preference: rowSizePreference, system: systemRowSize)
    }

    func makeCoordinator() -> DatabaseTreeOutlineCoordinator {
        DatabaseTreeOutlineCoordinator()
    }

    func makeNSView(context: Context) -> NSScrollView {
        let outlineView = DatabaseTreeNSOutlineView()
        let scrollView = SidebarOutlineScaffold.makeScrollView(
            outlineView: outlineView,
            configuration: SidebarOutlineScaffold.Configuration(
                columnIdentifier: "DatabaseTreeColumn",
                allowsMultipleSelection: true,
                rowSizePreference: rowSizePreference
            )
        )

        outlineView.dataSource = context.coordinator
        outlineView.delegate = context.coordinator
        outlineView.target = context.coordinator
        outlineView.setAccessibilityLabel(String(localized: "Tables and Views"))
        outlineView.doubleAction = #selector(DatabaseTreeOutlineCoordinator.handleDoubleClick)
        outlineView.selectionClearing = context.coordinator
        outlineView.primaryActionTarget = context.coordinator

        let menu = NSMenu()
        menu.delegate = context.coordinator
        outlineView.menu = menu

        outlineView.registerForDraggedTypes([.tableProSidebarObject])
        outlineView.setDraggingSourceOperationMask(.move, forLocal: true)
        outlineView.setDraggingSourceOperationMask([], forLocal: false)

        context.coordinator.attach(outlineView: outlineView)
        context.coordinator.update(from: self)
        return scrollView
    }

    func updateNSView(_ nsView: NSScrollView, context: Context) {
        SidebarOutlineScaffold.applyRowSize(rowSizePreference, to: nsView)
        context.coordinator.update(from: self)
    }
}

final class DatabaseTreeNSOutlineView: SidebarOutlineView {
    weak var selectionClearing: (any DatabaseTreeSelectionClearing)?
    weak var primaryActionTarget: DatabaseTreeOutlineCoordinator?

    // The first reload runs inside makeNSView, before SwiftUI puts the outline in a window, so a trace
    // that reload settled can only end on a frame from here.
    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        guard window != nil else { return }
        primaryActionTarget?.endSettledInteractionTraces()
        // A pending selection publishes window state, so finish SwiftUI's mount before delivering it.
        DispatchQueue.main.async { [weak self] in
            guard let self, self.window != nil else { return }
            self.primaryActionTarget?.viewModel?.objectListMounted.send()
        }
    }

    override func cancelOperation(_ sender: Any?) {
        super.cancelOperation(sender)
        selectionClearing?.clearSelection()
    }

    override func insertNewline(_ sender: Any?) {
        primaryActionTarget?.performPrimaryAction()
    }

    override func deleteBackward(_ sender: Any?) {
        removeFocusedRow(sender)
    }

    override func deleteForward(_ sender: Any?) {
        removeFocusedRow(sender)
    }

    private func removeFocusedRow(_ sender: Any?) {
        guard let target = primaryActionTarget, let command = target.keyboardRemoveCommand else {
            NSSound.beep()
            return
        }
        target.perform(command)
    }
}

@MainActor
protocol DatabaseTreeSelectionClearing: AnyObject {
    func clearSelection()
}

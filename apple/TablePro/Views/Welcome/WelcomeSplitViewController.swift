//
//  WelcomeSplitViewController.swift
//  TablePro
//

import AppKit
import SwiftUI

@MainActor
internal final class WelcomeSplitViewController: NSSplitViewController {
    internal static let sidebarWidth: CGFloat = 300
    // The list's narrowest width beside the sidebar. A narrower window hides the sidebar and gives the list all of it.
    internal static let listMinimumWidth: CGFloat = 460

    private let viewModel: WelcomeViewModel
    private var sidebarItem: NSSplitViewItem?

    internal var sidebarRevealWidth: CGFloat {
        Self.sidebarWidth + splitView.dividerThickness + Self.listMinimumWidth
    }

    internal init(viewModel: WelcomeViewModel) {
        self.viewModel = viewModel
        super.init(nibName: nil, bundle: nil)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("WelcomeSplitViewController does not support NSCoder init")
    }

    override internal func viewDidLoad() {
        super.viewDidLoad()

        let sidebar = NSHostingController(rootView: WelcomeSidebarPane(viewModel: viewModel))
        sidebar.sizingOptions = []
        // Not `navigationSidebar`: this one hides in a narrow window. With `canCollapse` off, no drag or Show Sidebar
        // hides it in a wide one, and its commands stay in the File and Help menus while it is hidden.
        let sidebarItem = NSSplitViewItem(sidebarWithViewController: sidebar)
        sidebarItem.canCollapse = false
        sidebarItem.collapseBehavior = .preferResizingSiblingsWithFixedSplitView
        sidebarItem.minimumThickness = Self.sidebarWidth
        sidebarItem.maximumThickness = Self.sidebarWidth
        sidebarItem.holdingPriority = .splitPaneHolding
        addSplitViewItem(sidebarItem)
        self.sidebarItem = sidebarItem

        let list = NSHostingController(
            rootView: WelcomeLibraryPane(viewModel: viewModel)
                .environment(\.appServices, .live)
        )
        list.sizingOptions = []
        let listItem = NSSplitViewItem(viewController: list)
        // Only so the split never holds the window above its minimum while the sidebar is still showing.
        listItem.minimumThickness = WelcomeWindowController.minimumContentSize.width - Self.sidebarWidth
            - splitView.dividerThickness
        addSplitViewItem(listItem)
    }

    // Tiling and full-screen Split View size the window through accessibility, where `canCollapseFromWindowResize`
    // never collapses a sidebar (measured), so the width decides here, as `CollapsingSplitViewController` does.
    override internal func viewDidLayout() {
        super.viewDidLayout()
        guard let sidebarItem else { return }
        let available = view.bounds.width
        guard available > 0 else { return }
        let hidesSidebar = available < sidebarRevealWidth
        // Before the guard: a reopened window starts with the panel showing, whatever the last one left in the model.
        if viewModel.isActionsPanelHidden != hidesSidebar {
            viewModel.isActionsPanelHidden = hidesSidebar
        }
        guard sidebarItem.isCollapsed != hidesSidebar else { return }
        sidebarItem.isCollapsed = hidesSidebar
    }
}

internal struct WelcomeSidebarPane: View {
    let viewModel: WelcomeViewModel

    var body: some View {
        WelcomeActionsPanel(actions: WelcomeActions(
            newConnection: { WindowOpener.shared.openConnectionForm() },
            openSampleDatabase: { viewModel.openSampleDatabase() },
            runImport: { command in
                switch command {
                case .connectionsFile: viewModel.importConnectionsFromFile()
                case .url: WindowOpener.shared.openConnectionFormForURL()
                case .otherApp: viewModel.importConnectionsFromApp()
                case .aws: viewModel.importConnectionsFromAWS()
                case .projectFolder: viewModel.openProjectFolder()
                }
            }
        ))
    }
}

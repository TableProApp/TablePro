//
//  WelcomeSplitViewController.swift
//  TablePro
//

import AppKit
import SwiftUI

@MainActor
internal final class WelcomeSplitViewController: NSSplitViewController {
    internal static let sidebarWidth: CGFloat = 300
    internal static let listMinimumWidth: CGFloat = 460

    private let viewModel: WelcomeViewModel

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
        let sidebarItem = NSSplitViewItem.navigationSidebar(sidebar)
        sidebarItem.minimumThickness = Self.sidebarWidth
        sidebarItem.maximumThickness = Self.sidebarWidth
        sidebarItem.holdingPriority = .splitPaneHolding
        addSplitViewItem(sidebarItem)

        let list = NSHostingController(
            rootView: WelcomeLibraryPane(viewModel: viewModel)
                .environment(\.appServices, .live)
        )
        list.sizingOptions = []
        let listItem = NSSplitViewItem(viewController: list)
        listItem.minimumThickness = Self.listMinimumWidth
        addSplitViewItem(listItem)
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

//
//  DataFileSplitViewController.swift
//  TablePro
//

import AppKit
import Combine
import SwiftUI

@MainActor
final class DataFileSplitViewController: NSSplitViewController {
    static let inspectorMinThickness: CGFloat = 270
    static let contentMinThickness: CGFloat = 360

    weak var dataFileDocument: DataFileDocument?
    let controller: DataFileController
    private let contentItem: NSSplitViewItem
    private let inspectorItem: NSSplitViewItem
    private let topBar: SplitItemTopBar
    private let topBarController: DataFileTopBarController
    private var cancellables: Set<AnyCancellable> = []
    var statisticsPopover: NSPopover?
    var sheetController: NSViewController?
    let exportPresenter = ExportSheetPresenter()

    init(document: DataFileDocument) {
        dataFileDocument = document
        controller = document.controller

        let reference = WeakSplitReference()
        let content = NSHostingController(rootView: DataFileContentView(
            controller: document.controller,
            onAddColumn: { reference.controller?.dataFileAddColumn(nil) },
            onTryAgain: { reference.controller?.dataFileDocument?.tryOpeningAgain() },
            onShowInFinder: {
                guard let url = reference.controller?.dataFileDocument?.fileURL else { return }
                RecoveryActionPerformer.reveal(url)
            }
        ))
        content.sizingOptions = []
        topBarController = DataFileTopBarController(controller: document.controller)
        topBar = SplitItemTopBar(content: content, bar: topBarController) { NSSplitViewItem(viewController: $0) }
        topBar.setHidden(true, animated: false)
        contentItem = topBar.item
        contentItem.minimumThickness = Self.contentMinThickness
        contentItem.holdingPriority = .defaultLow

        let inspector = NSHostingController(rootView: DataFileRowDetailsView(controller: document.controller))
        inspector.sizingOptions = []
        inspectorItem = NSSplitViewItem(inspectorWithViewController: inspector)
        inspectorItem.canCollapse = true
        inspectorItem.minimumThickness = Self.inspectorMinThickness
        inspectorItem.maximumThickness = NSSplitViewItem.unspecifiedDimension
        inspectorItem.holdingPriority = .splitPaneHolding
        inspectorItem.isCollapsed = true
        // A narrow window gives the grid its room first and folds the inspector away.
        inspectorItem.canCollapseFromWindowResize = true

        super.init(nibName: nil, bundle: nil)
        reference.controller = self
        topBarController.onVisibilityChange = { [weak self] visible in
            self?.topBar.setHidden(!visible, animated: true)
        }
        topBarController.startObserving()
        controller.gridAdapter.owner = self
        addSplitViewItem(contentItem)
        addSplitViewItem(inspectorItem)

        controller.$isInspectorVisible
            .removeDuplicates()
            .sink { [weak self] visible in
                self?.inspectorItem.animator().isCollapsed = !visible
            }
            .store(in: &cancellables)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) not supported")
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        splitView.autosaveName = SplitViewAutosaveName.current("com.TablePro.DataFileSplit")
    }

    override func splitViewDidResizeSubviews(_ notification: Notification) {
        super.splitViewDidResizeSubviews(notification)
        let visible = !inspectorItem.isCollapsed
        if controller.isInspectorVisible != visible {
            controller.isInspectorVisible = visible
        }
    }

    var dataFileWindowController: DataFileWindowController? {
        view.window?.windowController as? DataFileWindowController
    }

    func focusGrid() {
        controller.gridModel.focus()
    }

    override func validateUserInterfaceItem(_ item: NSValidatedUserInterfaceItem) -> Bool {
        guard let validation = validation(for: item.action, sender: item) else {
            return super.validateUserInterfaceItem(item)
        }
        if let menuItem = item as? NSMenuItem, let title = validation.title {
            menuItem.title = title
        }
        if let menuItem = item as? NSMenuItem, let state = validation.state {
            menuItem.state = state
        }
        return validation.isEnabled
    }
}

@MainActor
private final class WeakSplitReference {
    weak var controller: DataFileSplitViewController?
}

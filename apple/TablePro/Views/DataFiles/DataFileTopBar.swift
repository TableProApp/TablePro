//
//  DataFileTopBar.swift
//  TablePro
//

import AppKit
import Combine
import SwiftUI

// The filter bar and the notice about the file's shape, over the grid in the content item's top accessory, where AppKit
// draws the scroll edge (design.md, SplitItemTopBar).
struct DataFileTopBar: View {
    @ObservedObject var controller: DataFileController
    let onHeightChange: (CGFloat) -> Void

    var body: some View {
        VStack(spacing: 0) {
            if Self.showsFilterBar(controller) {
                DataFileFilterBar(controller: controller)
            }
            if let notice = Self.raggedNotice(controller) {
                NoticeBar(
                    severity: notice.severity,
                    message: notice.message,
                    detail: notice.detail,
                    actions: notice.actions,
                    onDismiss: notice.dismiss
                )
                .accessibilityIdentifier("data-file-ragged-notice")
            }
        }
        .frame(maxWidth: .infinity)
        .fixedSize(horizontal: false, vertical: true)
        .onGeometryChange(for: CGFloat.self) { proxy in
            proxy.size.height
        } action: { height in
            onHeightChange(height)
        }
    }

    static func showsFilterBar(_ controller: DataFileController) -> Bool {
        controller.filterState.isVisible && controller.loadState == .loaded
    }

    struct RaggedNotice {
        let severity: NoticeSeverity
        let message: String
        let detail: String?
        let actions: [PaneAction]
        let dismiss: (() -> Void)?
    }

    // Rows with more or fewer fields than the header read wrong without a word, so the count sits over the grid with a
    // way to see them; the status bar keeps the count after the notice is dismissed.
    static func raggedNotice(_ controller: DataFileController) -> RaggedNotice? {
        guard controller.loadState == .loaded, controller.raggedRowCount > 0 else { return nil }
        if controller.isShowingRaggedRows {
            return RaggedNotice(
                severity: .info,
                message: String(localized: "Showing Rows with a Different Number of Fields"),
                detail: nil,
                actions: controller.isBusy ? [] : [
                    PaneAction(String(localized: "Show All Rows"), identifier: "data-file-show-all-rows") { [weak controller] in
                        controller?.showAllRows()
                    },
                ],
                dismiss: nil
            )
        }
        guard !controller.isRaggedNoticeDismissed else { return nil }
        return RaggedNotice(
            severity: .warning,
            message: DataFileCountPhrase.raggedRows(controller.raggedRowCount),
            detail: String(localized: "Missing fields read as empty."),
            actions: controller.isBusy ? [] : [
                PaneAction(String(localized: "Show These Rows"), identifier: "data-file-show-ragged-rows") { [weak controller] in
                    controller?.showRaggedRows()
                },
            ],
            dismiss: { [weak controller] in controller?.isRaggedNoticeDismissed = true }
        )
    }

    static func hasContent(_ controller: DataFileController) -> Bool {
        showsFilterBar(controller) || raggedNotice(controller) != nil
    }
}

// Hosts the bar with no sizing of its own, so the split item's width never follows it; the height is the bar's own.
@MainActor
final class DataFileTopBarController: NSViewController {
    private let controller: DataFileController
    var onVisibilityChange: (Bool) -> Void = { _ in }
    private var heightConstraint: NSLayoutConstraint?
    private var observation: AnyCancellable?

    init(controller: DataFileController) {
        self.controller = controller
        super.init(nibName: nil, bundle: nil)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) not supported")
    }

    override func loadView() {
        let host = NSHostingView(rootView: DataFileTopBar(controller: controller) { [weak self] height in
            self?.apply(height: height)
        })
        host.sizingOptions = []
        let height = host.heightAnchor.constraint(equalToConstant: 0)
        height.isActive = true
        heightConstraint = height
        view = host
    }

    // Read from the model, since a hidden accessory may not lay out its content.
    func startObserving() {
        observation = controller.objectWillChange
            .receive(on: RunLoop.main)
            .sink { [weak self] _ in
                guard let self else { return }
                self.onVisibilityChange(DataFileTopBar.hasContent(self.controller))
            }
        onVisibilityChange(DataFileTopBar.hasContent(controller))
    }

    private func apply(height: CGFloat) {
        guard let heightConstraint, heightConstraint.constant != height else { return }
        heightConstraint.constant = height
    }
}

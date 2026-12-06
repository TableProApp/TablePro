//
//  WorkspaceRailListRow.swift
//  TablePro
//

import AppKit
import SwiftUI
import TableProConnectionLibrary

internal struct WorkspaceRailListRowModel: Equatable {
    internal enum Kind: Equatable {
        case connection
        case entry
    }

    internal let kind: Kind
    internal let connection: DatabaseConnection
    internal let title: String
    internal let detail: String?
    // Connection rows only: the state belongs to the connection, which every one of its entries shares.
    internal let status: ConnectionStatusPresentation?
    internal let transaction: SessionTransactionTracker.State?
    internal let help: String
    internal let accessibilityLabel: String
    internal let layout: WorkspaceRailMetrics.Layout

    // A connection with one entry names that entry on its second line, so the row stands for both.
    @MainActor
    internal static func connection(
        _ entries: [WorkspaceRailEntry],
        layout: WorkspaceRailMetrics.Layout
    ) -> WorkspaceRailListRowModel? {
        guard let lead = entries.first else { return nil }
        let environment = ConnectionEnvironment.stored(in: lead.connection.additionalFields)
        let environmentName = environment == .none ? nil : environment.displayName
        let single = entries.count == 1 ? lead : nil
        let container = single.map { WorkspaceRailCellView.singleLine($0.container) }.flatMap { $0.isBlank ? nil : $0 }
        let detail = [container, environmentName].compactMap(\.self).joined(separator: ", ")
        let name = WorkspaceRailCellView.singleLine(lead.connection.name)
        return WorkspaceRailListRowModel(
            kind: .connection,
            connection: lead.connection,
            title: name.isBlank ? (container ?? "") : name,
            detail: detail.isEmpty ? nil : detail,
            status: lead.presentation,
            transaction: single?.transaction,
            help: single.map { WorkspaceRailCellView.tooltipText(for: $0) }
                ?? WorkspaceRailCellView.tooltipText(forConnectionOf: lead),
            accessibilityLabel: single.map { WorkspaceRailCellView.voiceOverLabel(for: $0) }
                ?? WorkspaceRailCellView.voiceOverLabel(forConnectionOf: lead, entryCount: entries.count),
            layout: layout
        )
    }

    @MainActor
    internal static func entry(_ entry: WorkspaceRailEntry, layout: WorkspaceRailMetrics.Layout) -> WorkspaceRailListRowModel {
        WorkspaceRailListRowModel(
            kind: .entry,
            connection: entry.connection,
            title: WorkspaceRailCellView.labelText(for: entry),
            detail: nil,
            status: nil,
            transaction: entry.transaction,
            help: WorkspaceRailCellView.tooltipText(for: entry),
            accessibilityLabel: WorkspaceRailCellView.voiceOverLabel(for: entry),
            layout: layout
        )
    }

    // Under the connection's tile, so an entry reads as part of it.
    internal var leadingInset: CGFloat {
        kind == .entry ? (layout.iconSize * 0.75).rounded() : 0
    }
}

// SwiftUI hosted in the rail's outline, as the object list beside it hosts its rows: AppKit publishes the row's
// selection into `backgroundProminence`, so every semantic colour follows it.
internal struct WorkspaceRailListRow: View {
    let model: WorkspaceRailListRowModel

    var body: some View {
        HStack(spacing: 6) {
            leading
            VStack(alignment: .leading, spacing: 0) {
                Text(model.title)
                    .font(Font(model.layout.nameFont))
                    .lineLimit(1)
                    .truncationMode(.tail)
                if let detail = model.detail {
                    Text(detail)
                        .font(Font(model.layout.detailFont))
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .truncationMode(.middle)
                }
            }
            Spacer(minLength: 4)
            WorkspaceRailStateMarks(status: model.status, transaction: model.transaction)
        }
        .padding(.leading, model.leadingInset)
        .padding(.trailing, 2)
        .frame(maxHeight: .infinity)
        .help(model.help)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Text(model.accessibilityLabel))
    }

    @ViewBuilder
    private var leading: some View {
        switch model.kind {
        case .connection:
            ConnectionTile(
                type: model.connection.type,
                iconName: model.connection.iconName,
                identityColor: model.connection.identityColor,
                size: model.layout.iconSize
            )
        case .entry:
            Image(systemName: "cylinder")
                .font(Font(model.layout.nameFont))
                .symbolRenderingMode(.hierarchical)
                .foregroundStyle(.secondary)
                .accessibilityHidden(true)
        }
    }
}

// Only what needs the user: a held transaction, then the connection's state. Words go to help and VoiceOver.
internal struct WorkspaceRailStateMarks: View {
    let status: ConnectionStatusPresentation?
    let transaction: SessionTransactionTracker.State?

    var body: some View {
        HStack(spacing: 4) {
            if let transaction {
                Image(systemName: WorkspaceRailCellView.transactionSymbolName(for: transaction))
                    .imageScale(.small)
                    .selectionAwareTint(Color(nsColor: WorkspaceRailCellView.transactionTint(for: transaction)))
                    .accessibilityHidden(true)
            }
            if let status {
                ConnectionStatusMark(presentation: status)
            }
        }
        .fixedSize()
    }
}

@MainActor
internal final class WorkspaceRailListCellView: SidebarHostingCellView<WorkspaceRailListRow> {
    internal static let reuseIdentifier = NSUserInterfaceItemIdentifier("WorkspaceRailListCell")

    internal private(set) var model: WorkspaceRailListRowModel?

    internal func configure(_ model: WorkspaceRailListRowModel) {
        identifier = Self.reuseIdentifier
        self.model = model
        update(rootView: WorkspaceRailListRow(model: model))
    }

    // Neither outlet is set, so the drag image is the hosted row, drawn as it is off the selection.
    override var draggingImageComponents: [NSDraggingImageComponent] {
        guard let hosted = hostedView,
              let rep = hosted.bitmapImageRepForCachingDisplay(in: hosted.bounds) else {
            return super.draggingImageComponents
        }
        let style = backgroundStyle
        backgroundStyle = .normal
        hosted.layoutSubtreeIfNeeded()
        hosted.cacheDisplay(in: hosted.bounds, to: rep)
        backgroundStyle = style
        let image = NSImage(size: hosted.bounds.size)
        image.addRepresentation(rep)
        let component = NSDraggingImageComponent(key: .icon)
        component.contents = image
        component.frame = convert(hosted.bounds, from: hosted)
        return [component]
    }
}

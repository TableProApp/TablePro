//
//  WorkspaceRailCellView.swift
//  TablePro
//

import AppKit
import SwiftUI
import TableProConnectionLibrary

// A tile in the narrow strip. AppKit for its drag image, which snapshots the tile and label as AppKit draws them.
// The tile is `ConnectionTile`'s twin. The status mark is a badge on the tile's corner, so the label keeps the
// column's full width.
@MainActor
internal final class WorkspaceRailCellView: NSTableCellView {
    internal static let reuseIdentifier = NSUserInterfaceItemIdentifier("WorkspaceRailCell")

    private let tile = ConnectionTileView()
    private let label = WorkspaceRailCellView.makeLabel()
    private let statusMark = ConnectionStatusMarkView()
    // A symbol on the tile's corner, so a held transaction never shares a channel with the identity color.
    private let transactionBadge = NSImageView()
    private let content = NSLayoutGuide()
    private var tileWidthConstraint: NSLayoutConstraint?
    private var tileHeightConstraint: NSLayoutConstraint?
    private var badgeWidthConstraint: NSLayoutConstraint?
    private var badgeHeightConstraint: NSLayoutConstraint?
    private var markWidthConstraint: NSLayoutConstraint?
    private var markHeightConstraint: NSLayoutConstraint?
    private var contentTopConstraint: NSLayoutConstraint?
    private var entry: WorkspaceRailEntry?

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        buildHierarchy()
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("WorkspaceRailCellView does not support NSCoder init")
    }

    override internal func accessibilityPerformShowMenu() -> Bool {
        showEnclosingRowContextMenu() || super.accessibilityPerformShowMenu()
    }

    private static func makeLabel() -> NSTextField {
        let label = NSTextField(labelWithString: "")
        label.translatesAutoresizingMaskIntoConstraints = false
        label.alignment = .center
        label.usesSingleLineMode = true
        label.lineBreakMode = .byTruncatingMiddle
        label.maximumNumberOfLines = 1
        label.allowsExpansionToolTips = true
        return label
    }

    private func buildHierarchy() {
        identifier = Self.reuseIdentifier

        tile.translatesAutoresizingMaskIntoConstraints = false
        statusMark.translatesAutoresizingMaskIntoConstraints = false

        transactionBadge.translatesAutoresizingMaskIntoConstraints = false
        transactionBadge.imageScaling = .scaleProportionallyUpOrDown
        transactionBadge.isHidden = true

        addSubview(tile)
        addSubview(label)
        addSubview(statusMark)
        addSubview(transactionBadge)
        addLayoutGuide(content)
        // Neither outlet is set. A source list rewrites `textField` to its own font on every layout pass, which would
        // undo the caption style, and the tile is a view of its own that the drag image adds below.

        let width = tile.widthAnchor.constraint(equalToConstant: 24)
        let height = tile.heightAnchor.constraint(equalToConstant: 24)
        tileWidthConstraint = width
        tileHeightConstraint = height

        let badgeWidth = transactionBadge.widthAnchor.constraint(equalToConstant: Self.badgeSize(forIcon: 24))
        let badgeHeight = transactionBadge.heightAnchor.constraint(equalToConstant: Self.badgeSize(forIcon: 24))
        badgeWidthConstraint = badgeWidth
        badgeHeightConstraint = badgeHeight

        let markWidth = statusMark.widthAnchor.constraint(equalToConstant: Self.markSize(forIcon: 24))
        let markHeight = statusMark.heightAnchor.constraint(equalToConstant: Self.markSize(forIcon: 24))
        markWidthConstraint = markWidth
        markHeightConstraint = markHeight

        let contentTop = content.topAnchor.constraint(equalTo: topAnchor, constant: WorkspaceRailMetrics.medium.padding)
        contentTopConstraint = contentTop

        NSLayoutConstraint.activate([
            content.leadingAnchor.constraint(equalTo: leadingAnchor),
            content.trailingAnchor.constraint(equalTo: trailingAnchor),
            contentTop,

            tile.topAnchor.constraint(equalTo: content.topAnchor),
            tile.centerXAnchor.constraint(equalTo: content.centerXAnchor),
            width,
            height,

            label.topAnchor.constraint(equalTo: tile.bottomAnchor, constant: WorkspaceRailMetrics.iconLabelGap),
            label.leadingAnchor.constraint(equalTo: content.leadingAnchor, constant: 2),
            label.trailingAnchor.constraint(equalTo: content.trailingAnchor, constant: -2),
            label.bottomAnchor.constraint(equalTo: content.bottomAnchor),

            // Inside the tile's bottom edge, so it never reaches the label below.
            markWidth,
            markHeight,
            statusMark.centerXAnchor.constraint(equalTo: tile.trailingAnchor),
            statusMark.bottomAnchor.constraint(equalTo: tile.bottomAnchor),

            badgeWidth,
            badgeHeight,
            transactionBadge.centerXAnchor.constraint(equalTo: tile.trailingAnchor),
            transactionBadge.centerYAnchor.constraint(equalTo: tile.topAnchor),
        ])
    }

    // Proportional to the tile, so it holds at every sidebar icon size: 9pt at the medium rail.
    internal static func badgeSize(forIcon iconSize: CGFloat) -> CGFloat {
        (iconSize * 0.375).rounded()
    }

    // The status glyph is badge-sized; its backing adds a rim on each side.
    internal static func markSize(forIcon iconSize: CGFloat) -> CGFloat {
        badgeSize(forIcon: iconSize) + 2 * ConnectionStatusMarkView.rim
    }

    // Measured from a label built like the row's: NSTextField's line height differs from the font's metrics by up
    // to a point, and a row declared as a sum of constants left no slack for that.
    internal static func rowHeight(
        for layout: WorkspaceRailMetrics.Layout,
        opensGroup: Bool = true,
        closesGroup: Bool = true
    ) -> CGFloat {
        let label = makeLabel()
        label.attributedStringValue = labelValue("Ag", layout: layout)
        return topPadding(for: layout, opensGroup: opensGroup)
            + (closesGroup ? layout.padding : layout.stackedPadding)
            + layout.iconSize + WorkspaceRailMetrics.iconLabelGap
            + ceil(label.intrinsicContentSize.height)
    }

    private static func topPadding(for layout: WorkspaceRailMetrics.Layout, opensGroup: Bool) -> CGFloat {
        opensGroup ? layout.padding : layout.stackedPadding
    }

    internal func configure(
        entry: WorkspaceRailEntry,
        layout: WorkspaceRailMetrics.Layout,
        opensGroup: Bool = true
    ) {
        self.entry = entry
        contentTopConstraint?.constant = Self.topPadding(for: layout, opensGroup: opensGroup)
        tileWidthConstraint?.constant = layout.iconSize
        tileHeightConstraint?.constant = layout.iconSize
        tile.configure(connection: entry.connection, size: layout.iconSize)

        let badgeSize = Self.badgeSize(forIcon: layout.iconSize)
        badgeWidthConstraint?.constant = badgeSize
        badgeHeightConstraint?.constant = badgeSize
        transactionBadge.image = entry.transaction.flatMap {
            NSImage(systemSymbolName: Self.transactionSymbolName(for: $0), accessibilityDescription: nil)
        }
        transactionBadge.isHidden = entry.transaction == nil

        label.attributedStringValue = Self.labelValue(Self.labelText(for: entry), layout: layout)

        let markSize = Self.markSize(forIcon: layout.iconSize)
        markWidthConstraint?.constant = markSize
        markHeightConstraint?.constant = markSize
        applyTint()

        toolTip = Self.tooltipText(for: entry)
        setAccessibilityLabel(Self.voiceOverLabel(for: entry))
    }

    internal static func transactionSymbolName(for state: SessionTransactionTracker.State) -> String {
        switch state {
        case .open: ConnectionTransactionBarContent.openSymbolName
        case .aborted: ConnectionTransactionBarContent.abortedSymbolName
        }
    }

    internal static func transactionTint(for state: SessionTransactionTracker.State) -> NSColor {
        switch state {
        case .open: NoticeSeverity.warning.nsTint
        case .aborted: NoticeSeverity.error.nsTint
        }
    }

    // The icon and label outlets are empty, so both are drawn here, in the normal style as AppKit draws its own:
    // the image floats over the window, where selected-row white would vanish.
    override var draggingImageComponents: [NSDraggingImageComponent] {
        var components = super.draggingImageComponents
        let wasEmphasized = tile.isEmphasized
        tile.isEmphasized = false
        if let icon = snapshot(of: tile, key: .icon) { components.append(icon) }
        tile.isEmphasized = wasEmphasized
        guard let cell = label.cell else { return components }
        let style = cell.backgroundStyle
        cell.backgroundStyle = .normal
        if let text = snapshot(of: label, key: .label) { components.append(text) }
        cell.backgroundStyle = style
        return components
    }

    private func snapshot(of view: NSView, key: NSDraggingItem.ImageComponentKey) -> NSDraggingImageComponent? {
        guard let rep = view.bitmapImageRepForCachingDisplay(in: view.bounds) else { return nil }
        view.cacheDisplay(in: view.bounds, to: rep)
        let image = NSImage(size: view.bounds.size)
        image.addRepresentation(rep)
        let component = NSDraggingImageComponent(key: key)
        component.contents = image
        component.frame = convert(view.bounds, from: view)
        return component
    }

    private static func labelValue(_ text: String, layout: WorkspaceRailMetrics.Layout) -> NSAttributedString {
        let paragraph = NSMutableParagraphStyle()
        paragraph.alignment = .center
        paragraph.lineBreakMode = .byTruncatingMiddle
        return NSAttributedString(
            string: text,
            attributes: [
                .font: layout.tileFont,
                .foregroundColor: NSColor.labelColor,
                .paragraphStyle: paragraph,
            ]
        )
    }

    // The database or schema, as tiles of one connection share its glyph; the connection's name when it has none.
    // A container of spaces reads as none.
    internal static func labelText(for entry: WorkspaceRailEntry) -> String {
        let container = singleLine(entry.container)
        guard container.isBlank else { return container }
        let connection = singleLine(entry.connection.name)
        return connection.isBlank ? "" : connection
    }

    internal static func singleLine(_ value: String) -> String {
        value.components(separatedBy: .newlines).joined(separator: " ")
    }

    // A tinted symbol on the accent selection can vanish, so the selected row takes the selected-row foreground.
    override var backgroundStyle: NSView.BackgroundStyle {
        didSet { applyTint() }
    }

    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        applyTint()
    }

    private func applyTint() {
        let isEmphasized = backgroundStyle == .emphasized
        tile.isEmphasized = isEmphasized
        if let entry {
            statusMark.configure(entry.presentation, isEmphasized: isEmphasized)
        }
        transactionBadge.contentTintColor = isEmphasized
            ? nil
            : entry?.transaction.map(Self.transactionTint(for:))
    }

    internal static func tooltipText(for entry: WorkspaceRailEntry) -> String {
        var parts = connectionTooltipParts(for: entry.connection)
        if !entry.container.isEmpty {
            parts.insert(entry.container, at: min(parts.count, serverPartsEnd(for: entry.connection)))
        }
        if let help = entry.presentation.help {
            parts.append(help)
        }
        if let transaction = entry.transaction {
            parts.append(transactionTooltip(for: transaction))
        }
        return parts.joined(separator: ", ")
    }

    // A connection row with several entries under it: the entries carry their own help.
    internal static func tooltipText(forConnectionOf entry: WorkspaceRailEntry) -> String {
        var parts = connectionTooltipParts(for: entry.connection)
        if let help = entry.presentation.help {
            parts.append(help)
        }
        return parts.joined(separator: ", ")
    }

    // Name, engine and server, then environment and colour; a container goes after the server.
    private static func connectionTooltipParts(for connection: DatabaseConnection) -> [String] {
        var parts = [connection.name, connection.type.displayName]
        if let server = serverDescription(for: connection) {
            parts.append(server)
        }
        if let environment = environmentName(for: connection) {
            parts.append(environment)
        }
        if let identity = connection.identityColor {
            parts.append(String(format: String(localized: "Color: %@"), identity.displayName))
        }
        return parts
    }

    private static func serverPartsEnd(for connection: DatabaseConnection) -> Int {
        serverDescription(for: connection) == nil ? 2 : 3
    }

    private static func serverDescription(for connection: DatabaseConnection) -> String? {
        let server = connection.hostIsPlaceholder ? connection.pluginDestinationDescription : connection.host
        guard let server, !server.isEmpty else { return nil }
        return server
    }

    private static func environmentName(for connection: DatabaseConnection) -> String? {
        let environment = ConnectionEnvironment.stored(in: connection.additionalFields)
        return environment == .none ? nil : environment.displayName
    }

    internal static func voiceOverLabel(for entry: WorkspaceRailEntry) -> String {
        var parts = [entry.connection.name, entry.connection.type.displayName]
        if !entry.container.isEmpty {
            parts.append(String(format: containerFormat(for: entry.containerTarget), entry.container))
        }
        if let environment = environmentName(for: entry.connection) {
            parts.append(environment)
        }
        parts.append(entry.presentation.accessibilityStatus)
        if let transaction = entry.transaction {
            parts.append(transactionSpoken(for: transaction))
        }
        if let identity = entry.connection.identityColor {
            parts.append(String(format: String(localized: "color %@"), identity.displayName))
        }
        return parts.joined(separator: ", ")
    }

    internal static func voiceOverLabel(forConnectionOf entry: WorkspaceRailEntry, entryCount: Int) -> String {
        var parts = [entry.connection.name, entry.connection.type.displayName]
        if let environment = environmentName(for: entry.connection) {
            parts.append(environment)
        }
        parts.append(entry.presentation.accessibilityStatus)
        let format = entry.containerTarget == .schema
            ? String(localized: "%lld schemas open")
            : String(localized: "%lld databases open")
        parts.append(String(format: format, Int64(entryCount)))
        if let identity = entry.connection.identityColor {
            parts.append(String(format: String(localized: "color %@"), identity.displayName))
        }
        return parts.joined(separator: ", ")
    }

    private static func transactionTooltip(for state: SessionTransactionTracker.State) -> String {
        switch state {
        case .open: String(localized: "Transaction open")
        case .aborted: String(localized: "Transaction failed")
        }
    }

    private static func transactionSpoken(for state: SessionTransactionTracker.State) -> String {
        switch state {
        case .open: String(localized: "transaction open")
        case .aborted: String(localized: "transaction failed")
        }
    }

    private static func containerFormat(for target: ContainerSwitchTarget?) -> String {
        switch target {
        case .schema:
            return String(localized: "schema %@")
        case .database, nil:
            return String(localized: "database %@")
        }
    }
}

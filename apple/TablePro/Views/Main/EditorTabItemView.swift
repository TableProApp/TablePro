//
//  EditorTabItemView.swift
//  TablePro
//

import AppKit

extension NSPasteboard.PasteboardType {
    internal static let editorTab = NSPasteboard.PasteboardType("com.TablePro.editor-tab")
}

internal struct EditorTabContentLayout: Equatable {
    internal let leadingSlot: CGRect
    internal let symbol: CGRect
    internal let title: CGRect
    internal let trailingSlot: CGRect

    // The symbol and title sit in the middle of the tab and keep clear of a slot only while it shows something, so
    // one appearing moves a title only when there is no room for both.
    @MainActor
    internal init(
        bounds: CGRect,
        titleSize: CGSize,
        showsLeadingSlot: Bool,
        showsTrailingSlot: Bool,
        style: EditorTabStripStyle
    ) {
        let metrics = EditorTabStripLayout.self
        let slot = metrics.slotSize
        let gap = metrics.slotSpacing
        let kept = style.slotInset + slot + gap
        let minX = bounds.minX + (showsLeadingSlot ? kept : metrics.contentInset)
        let maxX = bounds.maxX - (showsTrailingSlot ? kept : metrics.contentInset)
        let width = min(slot + gap + ceil(titleSize.width), max(maxX - minX, 0))
        let titleWidth = max(width - slot - gap, 0)
        let titleHeight = ceil(titleSize.height)
        let startX = max(min((bounds.midX - width / 2).rounded(), maxX - width), minX)
        let slotY = (bounds.midY - slot / 2).rounded()
        let leadingX: CGFloat
        let trailingX: CGFloat
        switch style.slotPlacement {
        case .besideTitle:
            leadingX = startX - gap - slot
            trailingX = startX + width + gap
        case .atTabEdges:
            leadingX = bounds.minX + style.slotInset
            trailingX = bounds.maxX - style.slotInset - slot
        }
        leadingSlot = CGRect(x: leadingX, y: slotY, width: slot, height: slot)
        symbol = CGRect(x: startX, y: slotY, width: slot, height: slot)
        title = CGRect(
            x: symbol.maxX + gap,
            y: (bounds.midY - titleHeight / 2).rounded(),
            width: titleWidth,
            height: titleHeight
        )
        trailingSlot = CGRect(x: trailingX, y: slotY, width: slot, height: slot)
    }
}

// AppKit on purpose: a tab is a drag source, a key view and a tab button element, none of which a hosted view can be here.
// It draws nothing itself: the style gives the strip its selection or each tab a background, and the rest are system
// symbols, a label and controls.
@MainActor
internal final class EditorTabItemView: NSView {
    internal private(set) var item: EditorTabItem
    internal weak var strip: EditorTabStripView?

    internal var isHovered = false {
        didSet {
            guard isHovered != oldValue else { return }
            background?.isHovered = isHovered
            updateLeadingSlot()
            needsLayout = true
        }
    }

    internal var isWindowActive = true {
        didSet {
            guard isWindowActive != oldValue else { return }
            updateLeadingSlot()
            updateTitle()
            needsLayout = true
        }
    }

    internal let style: EditorTabStripStyle
    internal let background: EditorTabFlatBackground?

    internal let closeButton = NSButton()
    internal let pendingDot = NSImageView()
    internal let titleField = NSTextField(labelWithString: "")
    // Its own field, so a snapshot that rewrites the label never touches what is being typed.
    internal private(set) var renameField: EditorTabRenameField?
    private let symbolView = NSImageView()
    private let pinView = NSImageView()
    private let statusView = NSImageView()
    private let spinner = NSProgressIndicator()
    private var pressLocation: NSPoint?
    private var dragAwaitsRelease = false
    private var middlePressed = false

    internal init(item: EditorTabItem, style: EditorTabStripStyle = .current) {
        self.item = item
        self.style = style
        background = style.makeTabBackground?()
        super.init(frame: .zero)
        configureSubviews()
        apply(item)
    }

    @available(*, unavailable)
    internal required init?(coder: NSCoder) {
        fatalError("EditorTabItemView does not support NSCoder init")
    }

    override nonisolated internal var isFlipped: Bool { true }
    override internal var mouseDownCanMoveWindow: Bool { false }

    // HIG: people expect to act on a tab in an inactive window without bringing it forward first.
    override internal func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    internal func apply(_ newItem: EditorTabItem) {
        let symbolChanged = newItem.symbolName != item.symbolName || symbolView.image == nil
        item = newItem
        toolTip = newItem.tooltip
        background?.isSelected = newItem.isSelected
        if symbolChanged { updateSymbol() }
        updateTitle()
        updateStatus()
        updateLeadingSlot()
        needsLayout = true
    }

    private func configureSubviews() {
        if let background {
            background.frame = bounds
            background.autoresizingMask = [.width, .height]
            addSubview(background)
        }

        titleField.lineBreakMode = .byTruncatingTail
        titleField.maximumNumberOfLines = 1
        titleField.cell?.usesSingleLineMode = true
        titleField.setAccessibilityElement(false)
        addSubview(titleField)

        symbolView.imageScaling = .scaleProportionallyDown
        symbolView.setAccessibilityElement(false)
        addSubview(symbolView)

        pinView.image = Self.symbol("pin.fill", pointSize: EditorTabStripLayout.pinGlyphSize)
        pinView.setAccessibilityElement(false)
        addSubview(pinView)

        statusView.setAccessibilityElement(false)
        addSubview(statusView)

        spinner.style = .spinning
        spinner.controlSize = .small
        spinner.isDisplayedWhenStopped = false
        spinner.setAccessibilityElement(false)
        addSubview(spinner)

        pendingDot.image = Self.symbol("circle.fill", pointSize: EditorTabStripLayout.pendingDotSize)
        pendingDot.setAccessibilityElement(false)
        pendingDot.isHidden = true
        addSubview(pendingDot)

        closeButton.image = NSImage(systemSymbolName: "xmark", accessibilityDescription: String(localized: "Close Tab"))?
            .withSymbolConfiguration(NSImage.SymbolConfiguration(
                pointSize: EditorTabStripLayout.closeGlyphSize,
                weight: style.closeGlyphWeight
            ))
        closeButton.imagePosition = .imageOnly
        closeButton.isBordered = false
        closeButton.target = self
        closeButton.action = #selector(closeClicked)
        closeButton.toolTip = String(localized: "Close Tab")
        closeButton.setAccessibilityLabel(String(localized: "Close Tab"))
        closeButton.isHidden = true
        addSubview(closeButton)
    }

    private static func symbol(_ name: String, pointSize: CGFloat) -> NSImage? {
        NSImage(systemSymbolName: name, accessibilityDescription: nil)?
            .withSymbolConfiguration(NSImage.SymbolConfiguration(pointSize: pointSize, weight: .regular))
    }

    private func updateSymbol() {
        symbolView.image = NSImage(systemSymbolName: item.symbolName, accessibilityDescription: nil)?
            .withSymbolConfiguration(NSImage.SymbolConfiguration(textStyle: style.titleTextStyle, scale: .small))
    }

    private func updateTitle() {
        titleField.stringValue = item.title
        titleField.font = item.isPreview ? style.previewFont : style.titleFont
        let color = titleColor
        titleField.textColor = color
        symbolView.contentTintColor = color
        pinView.contentTintColor = color
        pendingDot.contentTintColor = color
        closeButton.contentTintColor = color
    }

    private var titleColor: NSColor {
        guard isWindowActive else {
            return item.isSelected ? .secondaryLabelColor : .tertiaryLabelColor
        }
        return item.isSelected ? .labelColor : .secondaryLabelColor
    }

    private func updateStatus() {
        switch item.status {
        case .idle, .running:
            statusView.image = nil
        case .finished:
            statusView.image = Self.status("checkmark.circle.fill", color: .controlAccentColor)
        case .failed:
            statusView.image = Self.status("exclamationmark.triangle.fill", color: NoticeSeverity.error.nsTint)
        }
        if item.status == .running {
            spinner.startAnimation(nil)
        } else {
            spinner.stopAnimation(nil)
        }
    }

    private static func status(_ name: String, color: NSColor) -> NSImage? {
        let configuration = NSImage.SymbolConfiguration(pointSize: EditorTabStripLayout.statusGlyphSize, weight: .regular)
            .applying(NSImage.SymbolConfiguration(hierarchicalColor: color))
        return NSImage(systemSymbolName: name, accessibilityDescription: nil)?.withSymbolConfiguration(configuration)
    }

    private var hasRoom: Bool {
        bounds.width >= EditorTabStripLayout.minimumContentWidth
    }

    // The close button shows under the pointer, on the selected tab too; unsaved changes keep a dot in its place.
    private func updateLeadingSlot() {
        let showsContent = hasRoom && !isRenaming
        let offersClose = showsContent && isHovered && isWindowActive
        closeButton.isHidden = !offersClose
        pendingDot.isHidden = !showsContent || offersClose || !item.hasPendingChanges
    }

    // The spinner first, then the outcome, then the pin: one slot, so a running pinned tab shows its spinner.
    private func updateTrailingSlot(showsContent: Bool) {
        let isRunning = item.status == .running
        let hasOutcome = item.status == .finished || item.status == .failed
        spinner.isHidden = !showsContent || !isRunning
        statusView.isHidden = !showsContent || isRunning || !hasOutcome
        pinView.isHidden = !showsContent || isRunning || hasOutcome || !item.isPinned
    }

    // MARK: - Renaming

    internal var isRenaming: Bool {
        renameField?.isHidden == false
    }

    internal func beginRename(text: String, placeholder: String, delegate: any NSTextFieldDelegate) -> NSTextField {
        let field = renameField ?? makeRenameField()
        field.stringValue = text
        field.placeholderString = placeholder
        field.delegate = delegate
        field.isHidden = false
        updateLeadingSlot()
        needsLayout = true
        layoutSubtreeIfNeeded()
        return field
    }

    @discardableResult
    internal func endRename() -> String {
        guard let field = renameField, !field.isHidden else { return "" }
        field.validateEditing()
        let text = field.stringValue
        field.delegate = nil
        field.isHidden = true
        updateLeadingSlot()
        needsLayout = true
        layoutSubtreeIfNeeded()
        return text
    }

    // The snapshot arrives a turn after the model changes, and the old name would show until then.
    internal func showTitle(_ title: String) {
        titleField.stringValue = title
        needsLayout = true
    }

    private func makeRenameField() -> EditorTabRenameField {
        let field = EditorTabRenameField()
        field.isBezeled = false
        field.drawsBackground = true
        field.isEditable = true
        field.isSelectable = true
        field.focusRingType = .default
        field.usesSingleLineMode = true
        field.alignment = .center
        field.font = style.titleFont
        (field.cell as? NSTextFieldCell)?.isScrollable = true
        // The cell is what assistive technology reads; a label set on the field never reaches it.
        field.cell?.setAccessibilityLabel(String(localized: "Tab Name"))
        field.cell?.setAccessibilityIdentifier("editor-tab-rename-field")
        field.isHidden = true
        addSubview(field)
        renameField = field
        return field
    }

    override internal func layout() {
        super.layout()
        let showsContent = hasRoom && !isRenaming
        titleField.isHidden = !showsContent
        symbolView.isHidden = !showsContent
        updateLeadingSlot()
        updateTrailingSlot(showsContent: showsContent)
        if let renameField, isRenaming {
            let inset = EditorTabStripLayout.renameFieldInset
            let height = ceil(renameField.intrinsicContentSize.height)
            renameField.frame = CGRect(
                x: inset,
                y: bounds.midY - height / 2,
                width: max(bounds.width - inset * 2, 0),
                height: height
            )
            return
        }
        guard showsContent else { return }

        let titleSize = titleField.sizeThatFits(NSSize(width: CGFloat.greatestFiniteMagnitude, height: bounds.height))
        let layout = EditorTabContentLayout(
            bounds: bounds,
            titleSize: titleSize,
            showsLeadingSlot: !closeButton.isHidden || !pendingDot.isHidden,
            showsTrailingSlot: !spinner.isHidden || !statusView.isHidden || !pinView.isHidden,
            style: style
        )
        closeButton.frame = layout.leadingSlot.insetBy(
            dx: -EditorTabStripLayout.closeButtonOutset,
            dy: -EditorTabStripLayout.closeButtonOutset
        )
        pendingDot.frame = layout.leadingSlot
        symbolView.frame = layout.symbol
        titleField.frame = layout.title
        spinner.frame = layout.trailingSlot
        statusView.frame = layout.trailingSlot
        pinView.frame = layout.trailingSlot
    }

    internal func dragImage() -> NSImage {
        let image = NSImage(size: bounds.size)
        guard let bitmap = bitmapImageRepForCachingDisplay(in: bounds) else { return image }
        cacheDisplay(in: bounds, to: bitmap)
        image.addRepresentation(bitmap)
        return image
    }

    @objc
    private func closeClicked() {
        strip?.commands?.close(item.id)
    }

    // MARK: - Pointer

    override internal func hitTest(_ point: NSPoint) -> NSView? {
        let local = convert(point, from: superview)
        guard bounds.contains(local) else { return nil }
        // A press in the name field places the caret rather than selecting the tab.
        if let renameField, isRenaming, renameField.frame.contains(local) { return super.hitTest(point) }
        if !closeButton.isHidden, closeButton.frame.contains(local) { return closeButton }
        return self
    }

    override internal func mouseDown(with event: NSEvent) {
        pressLocation = convert(event.locationInWindow, from: nil)
        dragAwaitsRelease = false
        strip?.activate(item.id, click: EditorTabClick(event: event))
    }

    override internal func mouseDragged(with event: NSEvent) {
        guard let start = pressLocation else { return }
        let point = convert(event.locationInWindow, from: nil)
        guard hypot(point.x - start.x, point.y - start.y) >= EditorTabStripLayout.dragThreshold else { return }
        pressLocation = nil
        guard let strip else { return }
        // Handled after the button already went up: a session would never see the release, so the queued release settles the drag.
        guard strip.isPrimaryButtonDown() else {
            dragAwaitsRelease = true
            strip.beginDeferredDrag()
            return
        }
        strip.beginDrag(of: self, with: event)
    }

    override internal func mouseUp(with event: NSEvent) {
        if dragAwaitsRelease {
            dragAwaitsRelease = false
            guard let window else { return }
            strip?.drop(self, releasedAt: window.convertPoint(toScreen: event.locationInWindow))
            return
        }
        // A drag clears the press, so only a release that stayed put reaches the strip.
        guard pressLocation != nil else { return }
        pressLocation = nil
        strip?.releaseClick(on: item.id)
    }

    override internal func otherMouseDown(with event: NSEvent) {
        guard event.isMiddleButton else {
            super.otherMouseDown(with: event)
            return
        }
        middlePressed = true
    }

    override internal func otherMouseUp(with event: NSEvent) {
        guard event.isMiddleButton, middlePressed else {
            super.otherMouseUp(with: event)
            return
        }
        endMiddleClick(atViewPoint: convert(event.locationInWindow, from: nil))
    }

    internal func beginMiddleClick() {
        middlePressed = true
    }

    // AppKit sends the release to the view that took the press, wherever the pointer went.
    internal func endMiddleClick(atViewPoint point: NSPoint) {
        guard middlePressed else { return }
        middlePressed = false
        guard bounds.contains(point) else { return }
        strip?.commands?.close(item.id)
    }

    override internal func menu(for event: NSEvent) -> NSMenu? {
        guard let commands = strip?.commands else { return nil }
        return EditorTabContextMenuBuilder.menu(for: item.id, commands: commands)
    }

    // MARK: - Keyboard

    override internal var acceptsFirstResponder: Bool { NSApp.isFullKeyboardAccessEnabled }
    override internal var canBecomeKeyView: Bool { NSApp.isFullKeyboardAccessEnabled }
    override internal var focusRingMaskBounds: NSRect { bounds }

    override internal func drawFocusRingMask() {
        let radius = style.tabCornerRadius
        NSBezierPath(roundedRect: bounds, xRadius: radius, yRadius: radius).fill()
    }

    override internal func keyDown(with event: NSEvent) {
        switch event.specialKey {
        case .leftArrow:
            strip?.moveFocus(from: self, by: -1)
        case .rightArrow:
            strip?.moveFocus(from: self, by: 1)
        case .carriageReturn, .enter:
            strip?.commands?.activate(item.id)
        default:
            guard event.charactersIgnoringModifiers == " " else {
                super.keyDown(with: event)
                return
            }
            strip?.commands?.activate(item.id)
        }
    }

    // MARK: - Accessibility

    override internal func isAccessibilityElement() -> Bool { true }
    override internal func accessibilityRole() -> NSAccessibility.Role? { .radioButton }
    override internal func accessibilitySubrole() -> NSAccessibility.Subrole? { .tabButtonSubrole }
    override internal func accessibilityLabel() -> String? { item.title }
    override internal func accessibilityIdentifier() -> String { "editor-tab" }
    override internal func accessibilityValue() -> Any? { NSNumber(value: item.isSelected) }
    override internal func accessibilityValueDescription() -> String? { item.accessibilityDescription }
    override internal func isAccessibilitySelected() -> Bool { item.isSelected }

    override internal func accessibilityPerformPress() -> Bool {
        strip?.commands?.activate(item.id)
        return strip?.commands != nil
    }

    override internal func accessibilityPerformShowMenu() -> Bool {
        guard let commands = strip?.commands else { return false }
        let menu = EditorTabContextMenuBuilder.menu(for: item.id, commands: commands)
        menu.popUp(positioning: nil, at: NSPoint(x: bounds.minX, y: bounds.maxY), in: self)
        return true
    }

    override internal func accessibilityCustomActions() -> [NSAccessibilityCustomAction]? {
        guard let commands = strip?.commands else { return nil }
        return EditorTabContextMenuBuilder.accessibilityActions(for: item.id, commands: commands)
    }
}

extension EditorTabItemView: NSDraggingSource {
    internal func draggingSession(
        _ session: NSDraggingSession,
        sourceOperationMaskFor context: NSDraggingContext
    ) -> NSDragOperation {
        context == .withinApplication ? .move : []
    }

    internal func ignoreModifierKeys(for session: NSDraggingSession) -> Bool { true }

    internal func draggingSession(_ session: NSDraggingSession, movedTo screenPoint: NSPoint) {
        strip?.dragMoved(to: screenPoint)
    }

    internal func draggingSession(
        _ session: NSDraggingSession,
        endedAt screenPoint: NSPoint,
        operation: NSDragOperation
    ) {
        strip?.dragDidEnd(of: self, at: screenPoint, operation: operation)
    }
}

// A press in the field places the caret; it must never start a window drag from the bar under the toolbar.
@MainActor
internal final class EditorTabRenameField: NSTextField {
    override internal var mouseDownCanMoveWindow: Bool { false }
}

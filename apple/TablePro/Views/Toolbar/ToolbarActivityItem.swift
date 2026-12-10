//
//  ToolbarActivityItem.swift
//  TablePro
//

import AppKit

// The toolbar's centre, after Xcode's scheme and destination: the database and schema as menus, the connection's status,
// then the Safe Mode level opening its menu. One item, so it centres, overflows and reads to VoiceOver as one thing.
@MainActor
internal final class ToolbarActivityItem: NSToolbarItem {
    internal var activityProvider: (@MainActor () -> ToolbarActivity)?

    internal var onStatusAction: (@MainActor () -> Void)? {
        get { activityView.onStatusAction }
        set { activityView.onStatusAction = newValue }
    }

    // The connected status word opens what the connection carries: server, transport and traffic.
    internal var onShowDetails: (@MainActor (NSView) -> Void)? {
        get { activityView.onShowDetails }
        set { activityView.onShowDetails = newValue }
    }

    private let activityView: ToolbarActivityView
    private let databaseEntry: NSMenuItem
    private let schemaEntry: NSMenuItem

    internal init(
        itemIdentifier: NSToolbarItem.Identifier,
        databaseMenuDelegate: any NSMenuDelegate,
        schemaMenuDelegate: any NSMenuDelegate,
        safeModeMenuDelegate: any NSMenuDelegate
    ) {
        activityView = ToolbarActivityView(
            databaseMenuDelegate: databaseMenuDelegate,
            schemaMenuDelegate: schemaMenuDelegate,
            safeModeMenuDelegate: safeModeMenuDelegate
        )
        databaseEntry = Self.submenuEntry(String(localized: "Database"), delegate: databaseMenuDelegate)
        schemaEntry = Self.submenuEntry(String(localized: "Schema"), delegate: schemaMenuDelegate)
        super.init(itemIdentifier: itemIdentifier)
        let label = String(localized: "Activity")
        self.label = label
        paletteLabel = label
        view = activityView
        visibilityPriority = .standard

        // A view-backed item overflows as an inert entry unless it brings its own.
        let overflow = NSMenu(title: label)
        overflow.delegate = self
        overflow.addItem(databaseEntry)
        overflow.addItem(schemaEntry)
        overflow.addItem(Self.submenuEntry(String(localized: "Safe Mode"), delegate: safeModeMenuDelegate))
        let entry = NSMenuItem(title: label, action: nil, keyEquivalent: "")
        entry.submenu = overflow
        menuFormRepresentation = entry
    }

    // A view item is validated only through this override; AppKit calls it on every pass.
    override internal func validate() {
        guard let activity = activityProvider?() else { return }
        activityView.apply(activity)
        apply(activity.database, to: databaseEntry)
        apply(activity.schema, to: schemaEntry)
    }

    private func apply(_ scope: ToolbarActivity.Scope?, to entry: NSMenuItem) {
        entry.isHidden = scope == nil
        guard let scope else { return }
        entry.title = scope.entityName
    }

    private static func submenuEntry(_ title: String, delegate: any NSMenuDelegate) -> NSMenuItem {
        let entry = NSMenuItem(title: title, action: nil, keyEquivalent: "")
        let menu = NSMenu()
        menu.delegate = delegate
        entry.submenu = menu
        return entry
    }
}

// NSToolbar validates only visible items, so an overflowed area kept the scopes of the workspace it last saw.
extension ToolbarActivityItem: NSMenuDelegate {
    internal func menuNeedsUpdate(_ menu: NSMenu) {
        validate()
    }
}

// A pull-down button shows its menu from the second item on, the first being its title, so each fill keeps a blank item
// first. The same delegates fill the overflow menu, which has no title item.
@MainActor
private final class PullDownMenuFiller: NSObject, NSMenuDelegate {
    private let filler: any NSMenuDelegate

    init(_ filler: any NSMenuDelegate) {
        self.filler = filler
    }

    func menuNeedsUpdate(_ menu: NSMenu) {
        filler.menuNeedsUpdate?(menu)
        menu.insertItem(NSMenuItem(title: "", action: nil, keyEquivalent: ""), at: 0)
    }

    // Filled on open only, never on a key event.
    func menuHasKeyEquivalent(
        _ menu: NSMenu,
        for event: NSEvent,
        target: AutoreleasingUnsafeMutablePointer<AnyObject?>,
        action: UnsafeMutablePointer<Selector?>
    ) -> Bool {
        false
    }
}

// A tooltip read as it shows, so the elapsed time is current without registering it again on every tick.
@MainActor
private final class RunSpinner: NSProgressIndicator, NSViewToolTipOwner {
    var helpProvider: (@MainActor () -> String)?
    private var toolTipTag: NSView.ToolTipTag?

    override func setFrameSize(_ newSize: NSSize) {
        super.setFrameSize(newSize)
        if let toolTipTag {
            removeToolTip(toolTipTag)
        }
        toolTipTag = addToolTip(bounds, owner: self, userData: nil)
    }

    func view(
        _ view: NSView,
        stringForToolTip tag: NSView.ToolTipTag,
        point: NSPoint,
        userData data: UnsafeMutableRawPointer?
    ) -> String {
        helpProvider?() ?? ""
    }
}

@MainActor
internal final class ToolbarActivityView: NSView {
    private let databaseButton: NSPopUpButton
    private let scopeSeparator = NSImageView()
    private let schemaButton: NSPopUpButton
    private let spinner = NSProgressIndicator()
    // The status word and, in its place, a run's spinner. The slot keeps the word's width, so a run moves nothing: the
    // reveal timer fires outside NSToolbar's validation pass, where the toolbar resized the area a few frames late and a
    // scope fitted to the old width blinked out.
    private let statusSlot = NSView()
    // A borderless button, so the word stays a word and a click opens the connection's details.
    private let statusLabel = NSButton(title: "", target: nil, action: nil)
    private let runSpinner = RunSpinner()
    private let statusButton = NSButton(title: "", target: nil, action: nil)
    private let safeModeButton: NSPopUpButton
    private let stack = NSStackView()
    // NSMenu holds its delegate weakly.
    private let menuFillers: [PullDownMenuFiller]
    private var activity = ToolbarActivity.empty
    private var runReveal = ToolbarRunReveal()
    private var revealTimer: Task<Void, Never>?
    private var idealWidth: CGFloat = 0
    private var scopeFit = ToolbarScopeFit.empty

    internal var onStatusAction: (@MainActor () -> Void)?
    internal var onShowDetails: (@MainActor (NSView) -> Void)?

    private static let maximumWidth: CGFloat = 520
    private static let databaseSymbol = "cylinder"
    private static let schemaSymbol = "square.stack.3d.up"
    internal static let scopeFloor: CGFloat = 64

    // Measured on macOS 27: NSToolbar sizes a view item within what its constraints allow at about priority 200. What
    // gives way in a short titlebar sits below that, so the area shrinks before it overflows; the status sits above it.
    private static let yieldsToToolbar = NSLayoutConstraint.Priority(100)

    internal init(
        databaseMenuDelegate: any NSMenuDelegate,
        schemaMenuDelegate: any NSMenuDelegate,
        safeModeMenuDelegate: any NSMenuDelegate
    ) {
        let fillers = [databaseMenuDelegate, schemaMenuDelegate, safeModeMenuDelegate].map(PullDownMenuFiller.init)
        menuFillers = fillers
        databaseButton = Self.pullDownButton(symbol: Self.databaseSymbol, filler: fillers[0])
        schemaButton = Self.pullDownButton(symbol: Self.schemaSymbol, filler: fillers[1])
        safeModeButton = Self.pullDownButton(symbol: SafeModeLevel.silent.iconName, filler: fillers[2])
        super.init(frame: .zero)
        configure()
        apply(.empty, force: true)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    private func configure() {
        scopeSeparator.image = NSImage(systemSymbolName: "chevron.forward", accessibilityDescription: nil)
        scopeSeparator.symbolConfiguration = NSImage.SymbolConfiguration(scale: .small)
        scopeSeparator.contentTintColor = .tertiaryLabelColor
        // An image view reads through its cell; hiding only the view left VoiceOver reading "Forward".
        scopeSeparator.cell?.setAccessibilityElement(false)

        for indicator in [spinner, runSpinner] {
            indicator.style = .spinning
            indicator.controlSize = .small
            indicator.isDisplayedWhenStopped = false
        }
        runSpinner.helpProvider = { [weak self] in self?.activity.runningText() ?? "" }

        statusLabel.isBordered = false
        statusLabel.font = NSFont.preferredFont(forTextStyle: .body)
        statusLabel.lineBreakMode = .byTruncatingTail
        statusLabel.target = self
        statusLabel.action = #selector(statusLabelClicked(_:))
        statusLabel.setContentCompressionResistancePriority(.defaultHigh + 10, for: .horizontal)
        // Outside a stack a hidden label keeps its constraints, so the slot holds its width.
        for view in [statusLabel, runSpinner] {
            view.translatesAutoresizingMaskIntoConstraints = false
            statusSlot.addSubview(view)
        }
        NSLayoutConstraint.activate([
            statusLabel.leadingAnchor.constraint(equalTo: statusSlot.leadingAnchor),
            statusLabel.trailingAnchor.constraint(equalTo: statusSlot.trailingAnchor),
            statusLabel.topAnchor.constraint(equalTo: statusSlot.topAnchor),
            statusLabel.bottomAnchor.constraint(equalTo: statusSlot.bottomAnchor),
            runSpinner.centerXAnchor.constraint(equalTo: statusSlot.centerXAnchor),
            runSpinner.centerYAnchor.constraint(equalTo: statusSlot.centerYAnchor),
        ])

        // Borderless inside the area's one capsule; the symbol takes the title's color, never a status tint.
        statusButton.isBordered = false
        statusButton.imagePosition = .imageLeading
        statusButton.font = NSFont.preferredFont(forTextStyle: .body)
        statusButton.target = self
        statusButton.action = #selector(statusButtonClicked(_:))
        statusButton.setContentCompressionResistancePriority(.defaultHigh + 10, for: .horizontal)

        safeModeButton.setContentCompressionResistancePriority(.defaultHigh + 10, for: .horizontal)
        // Both names truncate before a scope leaves (`ToolbarScopeFit`). The stack never detaches a scope itself: one
        // allowed to clip its views makes NSToolbar measure the whole area as empty.
        schemaButton.setContentCompressionResistancePriority(Self.yieldsToToolbar + 20, for: .horizontal)
        databaseButton.setContentCompressionResistancePriority(Self.yieldsToToolbar + 25, for: .horizontal)
        scopeSeparator.setContentCompressionResistancePriority(Self.yieldsToToolbar + 30, for: .horizontal)
        let schemaFloor = schemaButton.widthAnchor.constraint(greaterThanOrEqualToConstant: Self.scopeFloor)
        schemaFloor.priority = Self.yieldsToToolbar + 45
        let databaseFloor = databaseButton.widthAnchor.constraint(greaterThanOrEqualToConstant: Self.scopeFloor)
        databaseFloor.priority = Self.yieldsToToolbar + 46

        for view in [databaseButton, scopeSeparator, schemaButton, spinner, statusSlot, statusButton, safeModeButton] {
            stack.addArrangedSubview(view)
        }
        stack.orientation = .horizontal
        stack.alignment = .centerY
        stack.spacing = 6
        stack.edgeInsets = NSEdgeInsets(top: 0, left: 10, bottom: 0, right: 8)
        // The area's ideal width decides. A stack that hugged kept the area at the width it had with a scope hidden for
        // room, so the scope never came back once the toolbar had room for it.
        stack.setHuggingPriority(.init(1), for: .horizontal)
        stack.translatesAutoresizingMaskIntoConstraints = false
        addSubview(stack)

        // The ideal width is the intrinsic one: the toolbar grows the area to it and no further, and may shrink it.
        setContentHuggingPriority(.defaultLow, for: .horizontal)
        setContentCompressionResistancePriority(Self.yieldsToToolbar, for: .horizontal)
        NSLayoutConstraint.activate([
            stack.leadingAnchor.constraint(equalTo: leadingAnchor),
            stack.trailingAnchor.constraint(equalTo: trailingAnchor),
            stack.topAnchor.constraint(equalTo: topAnchor),
            stack.bottomAnchor.constraint(equalTo: bottomAnchor),
            widthAnchor.constraint(lessThanOrEqualToConstant: Self.maximumWidth),
            schemaFloor,
            databaseFloor,
        ])

        setAccessibilityElement(true)
        setAccessibilityRole(.group)
    }

    internal func apply(_ next: ToolbarActivity, force: Bool = false) {
        guard force || next != activity else { return }
        activity = next
        apply(next.database, to: databaseButton, symbol: Self.databaseSymbol)
        apply(next.schema, to: schemaButton, symbol: Self.schemaSymbol)
        databaseButton.isEnabled = next.isLive && next.database?.lockReason == nil
        schemaButton.isEnabled = next.isLive && next.schema?.lockReason == nil
        safeModeButton.isEnabled = next.isLive
        applySafeMode(next)
        applyStatus(next)
        refreshRunReveal()
        updateIdealWidth(natural: measureScopeFit())
        fitScopes()
    }

    // Read as VoiceOver asks, so a run's elapsed time is current without a timer.
    override internal func accessibilityLabel() -> String? {
        activity.accessibilityLabel()
    }

    private func applySafeMode(_ next: ToolbarActivity) {
        guard let safeMode = next.safeMode else {
            safeModeButton.isHidden = true
            return
        }
        safeModeButton.isHidden = false
        // A pull-down that keeps its own title draws its cell's item; `image` on the button changes nothing.
        (safeModeButton.cell as? NSPopUpButtonCell)?.menuItem?.image = NSImage(
            systemSymbolName: safeMode.level.iconName,
            accessibilityDescription: String(format: String(localized: "Safe Mode: %@"), safeMode.level.displayName)
        )
        safeModeButton.title = next.safeModeTitle
        safeModeButton.imagePosition = next.safeModeTitle.isEmpty ? .imageOnly : .imageLeading
        safeModeButton.toolTip = safeMode.toolTip
        safeModeButton.setAccessibilityLabel(next.safeModeAccessibilityLabel)
    }

    private func applyStatus(_ next: ToolbarActivity) {
        let title = next.statusTitle
        if next.needsConnection {
            statusButton.title = title
            // VoiceOver reads the image's description, which defaults to the symbol's own name ("flash off").
            statusButton.image = next.statusSymbol.flatMap { NSImage(systemSymbolName: $0, accessibilityDescription: title) }
            statusButton.toolTip = next.statusHelp
            statusButton.setAccessibilityHelp(next.statusHelp)
            statusButton.isEnabled = next.statusAction != nil
        }
        setHidden(!next.needsConnection, statusButton)
        setHidden(next.needsConnection, statusSlot)
        show(spinner, next.showsProgress)
        statusLabel.attributedTitle = NSAttributedString(
            string: next.needsConnection ? "" : title,
            attributes: [
                .font: NSFont.preferredFont(forTextStyle: .body),
                .foregroundColor: NSColor.secondaryLabelColor,
            ]
        )
        statusLabel.toolTip = next.needsConnection ? nil : next.statusHelp
        statusLabel.setAccessibilityHelp(String(localized: "Shows the server and the traffic of this connection"))
    }

    @objc private func statusLabelClicked(_ sender: NSButton) {
        onShowDetails?(sender)
    }

    @objc private func statusButtonClicked(_ sender: NSButton) {
        guard activity.statusAction != nil else { return }
        onStatusAction?()
    }

    // A run's spinner waits out the grace and then stays for the dwell (`ToolbarRunReveal`); a dial's shows at once.
    // A run's spinner takes the place of "Connected" rather than sit beside it, where it would read as a dial.
    private func refreshRunReveal() {
        revealTimer?.cancel()
        revealTimer = nil
        let wait = runReveal.update(isRunning: activity.isRunning, since: activity.runStartedAt, now: .now)
        let runShows = runReveal.isRevealed && activity.isUp
        setHidden(runShows, statusLabel)
        show(runSpinner, runShows)
        guard let wait, window != nil else { return }
        revealTimer = Task { @MainActor [weak self] in
            try? await Task.sleep(for: wait)
            guard !Task.isCancelled else { return }
            self?.refreshRunReveal()
        }
    }

    private func show(_ indicator: NSProgressIndicator, _ shows: Bool) {
        guard indicator.isHidden == shows else { return }
        indicator.isHidden = !shows
        if shows {
            indicator.startAnimation(nil)
        } else {
            indicator.stopAnimation(nil)
        }
    }

    override internal var intrinsicContentSize: NSSize {
        NSSize(width: idealWidth, height: NSView.noIntrinsicMetric)
    }

    override internal func layout() {
        fitScopes()
        super.layout()
    }

    // Returns the width with every scope the activity names shown. A scope hidden for room still counts, so the
    // thresholds hold while it is out; one the activity no longer names leaves now.
    @discardableResult
    private func measureScopeFit() -> CGFloat {
        showScopes(ToolbarScopeFit.Shown(
            database: activity.database != nil && !databaseButton.isHidden,
            schema: activity.schema != nil && !schemaButton.isHidden
        ))
        let database = activity.database == nil ? nil : Self.alignmentWidth(of: databaseButton)
        let schema = activity.schema == nil ? nil : Self.alignmentWidth(of: schemaButton)
        let separator = database != nil && schema != nil ? Self.alignmentWidth(of: scopeSeparator) : nil
        let hiddenForRoom = [(databaseButton, database), (schemaButton, schema), (scopeSeparator, separator)]
            .filter { view, _ in view.isHidden }
            .compactMap { _, width in width }
            .reduce(CGFloat(0)) { $0 + $1 + stack.spacing }
        let natural = stack.fittingSize.width + hiddenForRoom
        scopeFit = ToolbarScopeFit(
            natural: natural,
            spacing: stack.spacing,
            floor: Self.scopeFloor,
            database: database,
            schema: schema,
            separator: separator
        )
        return natural
    }

    // The area hugs what it shows, up to the cap; a long name truncates or leaves rather than widen it further.
    private func updateIdealWidth(natural: CGFloat) {
        let ideal = min(Self.maximumWidth, natural)
        guard ideal != idealWidth else { return }
        idealWidth = ideal
        invalidateIntrinsicContentSize()
    }

    private func fitScopes() {
        // Before the toolbar first sizes the area there is no width to fit.
        guard bounds.width > 0 else { return }
        showScopes(scopeFit.shown(at: bounds.width))
    }

    private func showScopes(_ shown: ToolbarScopeFit.Shown) {
        setHidden(!shown.database, databaseButton)
        setHidden(!shown.schema, schemaButton)
        setHidden(!(shown.database && shown.schema), scopeSeparator)
    }

    // Only on a change: hiding an arranged view re-plans the stack's constraints, and `layout()` calls this every pass.
    private func setHidden(_ hidden: Bool, _ view: NSView) {
        guard view.isHidden != hidden else { return }
        view.isHidden = hidden
    }

    // The stack lays out alignment rects, and a pop-up button's frame is wider than its alignment rect.
    private static func alignmentWidth(of view: NSView) -> CGFloat {
        view.alignmentRect(forFrame: NSRect(origin: .zero, size: view.fittingSize)).width
    }

    private func apply(_ scope: ToolbarActivity.Scope?, to button: NSPopUpButton, symbol: String) {
        guard let scope else { return }
        // VoiceOver names a pull-down by its item's image, which otherwise describes the symbol ("Cylinder shape").
        (button.cell as? NSPopUpButtonCell)?.menuItem?.image = NSImage(
            systemSymbolName: symbol,
            accessibilityDescription: scope.entityName
        )
        button.title = scope.name
        button.toolTip = scope.lockReason ?? String(format: String(localized: "Switch %@"), scope.entityName)
        button.setAccessibilityLabel(String(
            format: String(localized: "%1$@ %2$@", comment: "A container kind and its name, as in Database main"),
            scope.entityName,
            scope.name
        ))
    }

    override internal func viewWillMove(toWindow newWindow: NSWindow?) {
        super.viewWillMove(toWindow: newWindow)
        guard newWindow == nil else { return }
        revealTimer?.cancel()
        revealTimer = nil
    }

    override internal func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        guard window != nil else { return }
        refreshRunReveal()
    }

    // No bezel or arrow: the toolbar's glass draws one capsule around the whole area.
    private static func pullDownButton(symbol: String, filler: PullDownMenuFiller) -> NSPopUpButton {
        let menu = NSMenu()
        menu.delegate = filler
        let button = NSPopUpButton(
            title: "",
            image: NSImage(systemSymbolName: symbol, accessibilityDescription: nil),
            pullDownMenu: menu
        )
        button.isBordered = false
        (button.cell as? NSPopUpButtonCell)?.arrowPosition = .noArrow
        button.imagePosition = .imageLeading
        button.font = NSFont.preferredFont(forTextStyle: .body)
        return button
    }
}

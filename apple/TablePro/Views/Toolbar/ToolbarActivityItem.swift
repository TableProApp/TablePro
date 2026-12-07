//
//  ToolbarActivityItem.swift
//  TablePro
//

import AppKit

// The toolbar's centre, after Xcode's activity view: the database and schema as menus, the connection status, and the
// Safe Mode level opening its menu. One item, so it centres, overflows and reads to VoiceOver as one thing.
@MainActor
internal final class ToolbarActivityItem: NSToolbarItem {
    internal var activityProvider: (@MainActor () -> ToolbarActivity)?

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
        overflow.addItem(Self.submenuEntry(String(localized: "Safe Mode Level"), delegate: safeModeMenuDelegate))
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

@MainActor
internal final class ToolbarActivityView: NSView {
    private let databaseButton: NSPopUpButton
    private let scopeSeparator = NSImageView()
    private let schemaButton: NSPopUpButton
    private let spinner = NSProgressIndicator()
    private let statusLabel = NSTextField(labelWithString: "")
    private let safeModeButton: NSPopUpButton
    private let stack = NSStackView()
    // NSMenu holds its delegate weakly.
    private let menuFillers: [PullDownMenuFiller]
    private var activity = ToolbarActivity.empty
    private var elapsedTicker: Task<Void, Never>?
    private var idealWidth = ToolbarActivityView.restingWidth
    private var scopeFit = ToolbarScopeFit.empty

    // Room for a database, a schema and the status at rest, and more for long names up to the cap.
    private static let restingWidth: CGFloat = 380
    private static let maximumWidth: CGFloat = 520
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
        databaseButton = Self.pullDownButton(symbol: "cylinder", filler: fillers[0])
        schemaButton = Self.pullDownButton(symbol: "square.stack.3d.up", filler: fillers[1])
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
        safeModeButton.imagePosition = .imageOnly

        scopeSeparator.image = NSImage(systemSymbolName: "chevron.forward", accessibilityDescription: nil)
        scopeSeparator.symbolConfiguration = NSImage.SymbolConfiguration(scale: .small)
        scopeSeparator.contentTintColor = .tertiaryLabelColor
        // An image view reads through its cell; hiding only the view left VoiceOver reading "Forward".
        scopeSeparator.cell?.setAccessibilityElement(false)

        spinner.style = .spinning
        spinner.controlSize = .small
        spinner.isDisplayedWhenStopped = false

        statusLabel.font = NSFont.preferredFont(forTextStyle: .body)
        statusLabel.textColor = .secondaryLabelColor
        statusLabel.lineBreakMode = .byTruncatingTail
        statusLabel.setContentCompressionResistancePriority(.defaultHigh + 10, for: .horizontal)
        // Both names truncate before a scope leaves (`ToolbarScopeFit`). The stack never detaches a scope itself: one
        // allowed to clip its views makes NSToolbar measure the whole area as empty.
        schemaButton.setContentCompressionResistancePriority(Self.yieldsToToolbar + 20, for: .horizontal)
        databaseButton.setContentCompressionResistancePriority(Self.yieldsToToolbar + 25, for: .horizontal)
        scopeSeparator.setContentCompressionResistancePriority(Self.yieldsToToolbar + 30, for: .horizontal)
        let schemaFloor = schemaButton.widthAnchor.constraint(greaterThanOrEqualToConstant: Self.scopeFloor)
        schemaFloor.priority = Self.yieldsToToolbar + 45
        let databaseFloor = databaseButton.widthAnchor.constraint(greaterThanOrEqualToConstant: Self.scopeFloor)
        databaseFloor.priority = Self.yieldsToToolbar + 46

        let spacer = NSView()
        spacer.setContentHuggingPriority(.init(1), for: .horizontal)
        spacer.setContentCompressionResistancePriority(.init(1), for: .horizontal)

        for view in [databaseButton, scopeSeparator, schemaButton, spacer, spinner, statusLabel, safeModeButton] {
            stack.addArrangedSubview(view)
        }
        stack.orientation = .horizontal
        stack.alignment = .centerY
        stack.spacing = 6
        stack.edgeInsets = NSEdgeInsets(top: 0, left: 10, bottom: 0, right: 8)
        stack.setHuggingPriority(.defaultLow, for: .horizontal)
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
        apply(next.database, to: databaseButton)
        apply(next.schema, to: schemaButton)

        let isLive: Bool
        switch next.status {
        case .connected, .running, .reconnecting: isLive = true
        case .connecting, .disconnected: isLive = false
        }
        databaseButton.isEnabled = isLive && next.database?.lockReason == nil
        schemaButton.isEnabled = isLive && next.schema?.lockReason == nil
        safeModeButton.isEnabled = isLive

        if let safeMode = next.safeMode {
            safeModeButton.isHidden = false
            // A pull-down that keeps its own title draws its cell's item; `image` on the button changes nothing.
            (safeModeButton.cell as? NSPopUpButtonCell)?.menuItem?.image = NSImage(
                systemSymbolName: safeMode.level.iconName,
                accessibilityDescription: safeMode.level.displayName
            )
            safeModeButton.toolTip = safeMode.toolTip
            safeModeButton.setAccessibilityLabel(String(format: String(localized: "Safe Mode: %@"), safeMode.level.displayName))
        } else {
            safeModeButton.isHidden = true
        }

        statusLabel.toolTip = next.failureMessage
        // Hidden at rest, so the stack gives its width to the names.
        spinner.isHidden = !next.isBusy
        if next.isBusy {
            spinner.startAnimation(nil)
        } else {
            spinner.stopAnimation(nil)
        }
        updateStatusText()
        updateElapsedTimer()
        updateIdealWidth(natural: measureScopeFit())
        fitScopes()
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

    // Not on the elapsed-time tick, so a running query never resizes the titlebar's centre. With no database or schema
    // to name (a SQLite file), the area hugs its status rather than leaving the resting room empty.
    private func updateIdealWidth(natural: CGFloat) {
        let floor = activity.database == nil && activity.schema == nil ? 0 : Self.restingWidth
        let ideal = min(Self.maximumWidth, max(floor, natural))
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

    private func apply(_ scope: ToolbarActivity.Scope?, to button: NSPopUpButton) {
        guard let scope else { return }
        button.title = scope.name
        button.toolTip = scope.lockReason ?? String(format: String(localized: "Switch %@"), scope.entityName)
        button.setAccessibilityLabel(String(
            format: String(localized: "%1$@ %2$@", comment: "A container kind and its name, as in Database main"),
            scope.entityName,
            scope.name
        ))
    }

    private func updateStatusText() {
        let now = ContinuousClock.now
        let text = activity.statusText(at: now)
        setAccessibilityLabel(activity.accessibilityLabel(at: now))
        guard statusLabel.stringValue != text else { return }
        let previousWidth = statusLabel.intrinsicContentSize.width
        statusLabel.stringValue = text
        // A run's elapsed time widens the status and leaves the scopes less room.
        guard statusLabel.intrinsicContentSize.width != previousWidth else { return }
        measureScopeFit()
        needsLayout = true
    }

    // Only while a run on screen reports its elapsed time; a tenth of a second is the precision it shows.
    private func updateElapsedTimer() {
        guard window != nil, case .running(let since?) = activity.status, since <= .now else {
            stopElapsedTicker()
            return
        }
        guard elapsedTicker == nil else { return }
        elapsedTicker = Task { @MainActor [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .milliseconds(100))
                guard let self, !Task.isCancelled else { return }
                self.updateStatusText()
            }
        }
    }

    private func stopElapsedTicker() {
        elapsedTicker?.cancel()
        elapsedTicker = nil
    }

    override internal func viewWillMove(toWindow newWindow: NSWindow?) {
        super.viewWillMove(toWindow: newWindow)
        guard newWindow == nil else { return }
        stopElapsedTicker()
    }

    override internal func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        guard window != nil else { return }
        updateElapsedTimer()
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

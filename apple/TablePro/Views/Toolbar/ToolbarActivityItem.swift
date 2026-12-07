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
            databaseMenu: Self.menu(delegate: databaseMenuDelegate),
            schemaMenu: Self.menu(delegate: schemaMenuDelegate),
            safeModeMenu: Self.menu(delegate: safeModeMenuDelegate)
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

    private static func menu(delegate: any NSMenuDelegate) -> NSMenu {
        let menu = NSMenu()
        menu.delegate = delegate
        return menu
    }

    private static func submenuEntry(_ title: String, delegate: any NSMenuDelegate) -> NSMenuItem {
        let entry = NSMenuItem(title: title, action: nil, keyEquivalent: "")
        entry.submenu = menu(delegate: delegate)
        return entry
    }
}

@MainActor
internal final class ToolbarActivityView: NSView {
    private let databaseButton = ToolbarActivityView.menuButton(symbol: "cylinder")
    private let scopeSeparator = NSImageView()
    private let schemaButton = ToolbarActivityView.menuButton(symbol: "square.stack.3d.up")
    private let spinner = NSProgressIndicator()
    private let statusLabel = NSTextField(labelWithString: "")
    private let safeModeButton = ToolbarActivityView.menuButton(symbol: SafeModeLevel.silent.iconName)
    private let stack = NSStackView()
    private let databaseMenu: NSMenu
    private let schemaMenu: NSMenu
    private let safeModeMenu: NSMenu
    private var activity = ToolbarActivity.empty
    private var elapsedTicker: Task<Void, Never>?
    private var idealWidth = ToolbarActivityView.restingWidth

    // Room for a database, a schema and the status at rest, and more for long names up to the cap.
    private static let restingWidth: CGFloat = 380
    private static let maximumWidth: CGFloat = 520

    // Measured on macOS 27: NSToolbar sizes a view item within what its constraints allow at about priority 200. What
    // gives way in a short titlebar sits below that, so the area shrinks before it overflows; the status sits above it.
    private static let yieldsToToolbar = NSLayoutConstraint.Priority(100)

    internal init(databaseMenu: NSMenu, schemaMenu: NSMenu, safeModeMenu: NSMenu) {
        self.databaseMenu = databaseMenu
        self.schemaMenu = schemaMenu
        self.safeModeMenu = safeModeMenu
        super.init(frame: .zero)
        configure()
        apply(.empty, force: true)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    private func configure() {
        databaseButton.target = self
        databaseButton.action = #selector(showDatabaseMenu(_:))
        schemaButton.target = self
        schemaButton.action = #selector(showSchemaMenu(_:))
        safeModeButton.target = self
        safeModeButton.action = #selector(showSafeModeMenu(_:))
        safeModeButton.imagePosition = .imageOnly

        scopeSeparator.image = NSImage(systemSymbolName: "chevron.forward", accessibilityDescription: nil)
        scopeSeparator.symbolConfiguration = NSImage.SymbolConfiguration(scale: .small)
        scopeSeparator.contentTintColor = .tertiaryLabelColor
        // Scaled, not clipped, so the chevron is gone by the time the schema it points at starts to go.
        scopeSeparator.imageScaling = .scaleProportionallyDown
        scopeSeparator.setAccessibilityElement(false)

        spinner.style = .spinning
        spinner.controlSize = .small
        spinner.isDisplayedWhenStopped = false

        statusLabel.font = NSFont.preferredFont(forTextStyle: .body)
        statusLabel.textColor = .secondaryLabelColor
        statusLabel.lineBreakMode = .byTruncatingTail
        statusLabel.setContentCompressionResistancePriority(.defaultHigh + 10, for: .horizontal)
        // Narrowing, both names truncate to their floor, then the schema leaves with its chevron, then the database. A
        // button squeezed past its floor dropped its title and kept its symbol; past it the stack detaches instead.
        schemaButton.setContentCompressionResistancePriority(Self.yieldsToToolbar + 20, for: .horizontal)
        databaseButton.setContentCompressionResistancePriority(Self.yieldsToToolbar + 25, for: .horizontal)
        scopeSeparator.setContentCompressionResistancePriority(Self.yieldsToToolbar + 30, for: .horizontal)
        let schemaFloor = schemaButton.widthAnchor.constraint(greaterThanOrEqualToConstant: 64)
        schemaFloor.priority = Self.yieldsToToolbar + 45
        let databaseFloor = databaseButton.widthAnchor.constraint(greaterThanOrEqualToConstant: 64)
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
        stack.setClippingResistancePriority(Self.yieldsToToolbar + 40, for: .horizontal)
        let schemaLeavesFirst = NSStackView.VisibilityPriority(
            rawValue: NSStackView.VisibilityPriority.detachOnlyIfNecessary.rawValue - 1
        )
        stack.setVisibilityPriority(schemaLeavesFirst, for: scopeSeparator)
        stack.setVisibilityPriority(schemaLeavesFirst, for: schemaButton)
        stack.setVisibilityPriority(.detachOnlyIfNecessary, for: databaseButton)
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
        scopeSeparator.isHidden = next.database == nil || next.schema == nil

        let isLive: Bool
        switch next.status {
        case .connected, .running, .reconnecting: isLive = true
        case .connecting, .disconnected: isLive = false
        }
        databaseButton.isEnabled = isLive
        schemaButton.isEnabled = isLive
        safeModeButton.isEnabled = isLive

        if let safeMode = next.safeMode {
            safeModeButton.isHidden = false
            safeModeButton.image = NSImage(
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
        updateIdealWidth()
    }

    override internal var intrinsicContentSize: NSSize {
        NSSize(width: idealWidth, height: NSView.noIntrinsicMetric)
    }

    // Not on the elapsed-time tick, so a running query never resizes the titlebar's centre. With no database or schema
    // to name (a SQLite file), the area hugs its status rather than leaving the resting room empty.
    private func updateIdealWidth() {
        let floor = activity.database == nil && activity.schema == nil ? 0 : Self.restingWidth
        let ideal = min(Self.maximumWidth, max(floor, stack.fittingSize.width))
        guard ideal != idealWidth else { return }
        idealWidth = ideal
        invalidateIntrinsicContentSize()
    }

    private func apply(_ scope: ToolbarActivity.Scope?, to button: NSButton) {
        button.isHidden = scope == nil
        guard let scope else { return }
        button.title = scope.name
        button.toolTip = String(format: String(localized: "Switch %@"), scope.entityName)
        button.setAccessibilityLabel(String(
            format: String(localized: "%1$@ %2$@", comment: "A container kind and its name, as in Database main"),
            scope.entityName,
            scope.name
        ))
    }

    private func updateStatusText() {
        let now = ContinuousClock.now
        let text = activity.statusText(at: now)
        if statusLabel.stringValue != text {
            statusLabel.stringValue = text
        }
        setAccessibilityLabel(activity.accessibilityLabel(at: now))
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

    @objc private func showDatabaseMenu(_ sender: NSButton) {
        show(databaseMenu, from: sender)
    }

    @objc private func showSchemaMenu(_ sender: NSButton) {
        show(schemaMenu, from: sender)
    }

    @objc private func showSafeModeMenu(_ sender: NSButton) {
        show(safeModeMenu, from: sender)
    }

    private func show(_ menu: NSMenu, from button: NSButton) {
        let below = NSPoint(x: 0, y: button.isFlipped ? button.bounds.maxY + 4 : -4)
        menu.popUp(positioning: nil, at: below, in: button)
    }

    private static func menuButton(symbol: String) -> NSButton {
        let button = NSButton(title: "", target: nil, action: nil)
        button.isBordered = false
        button.image = NSImage(systemSymbolName: symbol, accessibilityDescription: nil)
        button.imagePosition = .imageLeading
        button.imageHugsTitle = true
        button.font = NSFont.preferredFont(forTextStyle: .body)
        button.lineBreakMode = .byTruncatingTail
        // Opens on press, the way a pop-up button does.
        button.sendAction(on: .leftMouseDown)
        button.setAccessibilityRole(.menuButton)
        return button
    }
}

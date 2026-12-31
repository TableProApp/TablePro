//
//  DialogScaffold.swift
//  TablePro
//

import SwiftUI

struct DialogAction {
    let title: String
    let isDestructive: Bool
    let isEnabled: Bool
    let identifier: String?
    let perform: @MainActor () -> Void

    init(
        _ title: String,
        isDestructive: Bool = false,
        isEnabled: Bool = true,
        identifier: String? = nil,
        perform: @escaping @MainActor () -> Void
    ) {
        self.title = title
        self.isDestructive = isDestructive
        self.isEnabled = isEnabled
        self.identifier = identifier
        self.perform = perform
    }
}

// AlertHelper's destructive shape: Return confirms nothing, and Escape or Command-Period cancels.
struct DialogFooterKeys: Equatable {
    enum Key: Equatable {
        case defaultAction
        case cancelAction
        case none
    }

    let primary: Key
    let cancel: Key

    init(primaryTakesReturn: Bool) {
        primary = primaryTakesReturn ? .defaultAction : .none
        cancel = .cancelAction
    }

    init(primaryIsDestructive: Bool) {
        self.init(primaryTakesReturn: !primaryIsDestructive)
    }
}

// Every sheet: title, lead line, content, then the footer with Cancel and the primary trailing. A sheet that reports how
// a job ended shows its severity beside the title.
struct DialogScaffold<Content: View, Auxiliary: View, Actions: View>: View {
    private let title: String
    private let lead: String?
    private let severity: NoticeSeverity?
    private let fillsHeight: Bool
    private let content: Content
    private let auxiliary: Auxiliary
    private let actions: Actions

    init(
        _ title: String,
        lead: String? = nil,
        severity: NoticeSeverity? = nil,
        fillsHeight: Bool = true,
        @ViewBuilder content: () -> Content,
        @ViewBuilder auxiliary: () -> Auxiliary,
        @ViewBuilder actions: () -> Actions
    ) {
        self.title = title
        self.lead = lead
        self.severity = severity
        self.fillsHeight = fillsHeight
        self.content = content()
        self.auxiliary = auxiliary()
        self.actions = actions()
    }

    var body: some View {
        VStack(alignment: .leading) {
            VStack(alignment: .leading) {
                HStack(alignment: .firstTextBaseline) {
                    if let severity {
                        Image(systemName: severity.symbolName)
                            .foregroundStyle(severity.tint)
                            .accessibilityHidden(true)
                    }
                    Text(title)
                        .accessibilityAddTraits(.isHeader)
                        .accessibilityIdentifier("dialog-title")
                }
                .font(.title2.bold())
                if let lead {
                    Text(lead)
                        .font(.title3)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                        // A sheet's least height is measured at no width at all. There the lead took a line for each letter,
                        // and macOS 13 opened Copy To 1,299 pt tall, its buttons below the screen.
                        .frame(minWidth: 280, alignment: .leading)
                        .accessibilityIdentifier("dialog-lead")
                }
            }
            // A fitted sheet keeps the height it opened at when its content shrinks, so the content reads from the top. A root
            // a decision window sizes from its own measure does not fill: it would measure as tall as any proposal (#2930).
            content
                .padding(.vertical)
                .frame(maxWidth: .infinity, maxHeight: fillsHeight ? .infinity : nil, alignment: .topLeading)
            DialogFooter {
                auxiliary
            } actions: {
                actions
            }
        }
        .padding()
    }
}

extension DialogScaffold where Auxiliary == EmptyView {
    init(
        _ title: String,
        lead: String? = nil,
        severity: NoticeSeverity? = nil,
        fillsHeight: Bool = true,
        @ViewBuilder content: () -> Content,
        @ViewBuilder actions: () -> Actions
    ) {
        self.init(
            title,
            lead: lead,
            severity: severity,
            fillsHeight: fillsHeight,
            content: content,
            auxiliary: { EmptyView() },
            actions: actions
        )
    }
}

extension DialogScaffold where Auxiliary == EmptyView, Actions == DialogButtons {
    init(
        _ title: String,
        lead: String? = nil,
        primary: DialogAction,
        cancel: DialogAction,
        @ViewBuilder content: () -> Content
    ) {
        self.init(title, lead: lead, content: content) {
            DialogButtons(primary: primary, cancel: cancel)
        }
    }
}

// Cancel first and the primary last, as `DialogFooter` lays them out.
struct DialogButtons: View {
    let primary: DialogAction
    let cancel: DialogAction

    var body: some View {
        let keys = DialogFooterKeys(primaryIsDestructive: primary.isDestructive)
        Button(cancel.title) { cancel.perform() }
            .keyboardShortcut(for: keys.cancel)
            .secondaryActionStyle()
            .disabled(!cancel.isEnabled)
            .identified(by: cancel.identifier)
        primaryButton
            .keyboardShortcut(for: keys.primary)
            .disabled(!primary.isEnabled)
            .identified(by: primary.identifier)
    }

    @ViewBuilder
    private var primaryButton: some View {
        if primary.isDestructive {
            Button(primary.title, role: .destructive) { primary.perform() }
                .secondaryActionStyle()
        } else {
            Button(primary.title) { primary.perform() }
                .primaryActionStyle()
        }
    }
}

extension View {
    @ViewBuilder
    func keyboardShortcut(for key: DialogFooterKeys.Key) -> some View {
        switch key {
        case .defaultAction:
            keyboardShortcut(.defaultAction)
        case .cancelAction:
            keyboardShortcut(.cancelAction)
        case .none:
            self
        }
    }

    // A sheet takes its content's ideal size, and a tall one stops at its window: it hangs below the tab bar, so in a
    // short window its footer fell under the Dock. Measured on macOS 27 in a 480 pt window, a sheet wanting 555 pt came
    // out 440 pt under `.page.fitted` and 555 pt under `.fitted`. Before macOS 15 the hosting controller sizes it.
    @ViewBuilder
    func fittedSheet(
        minWidth: CGFloat,
        idealWidth: CGFloat,
        minHeight: CGFloat? = nil,
        idealHeight: CGFloat? = nil
    ) -> some View {
        let framed = frame(minWidth: minWidth, idealWidth: idealWidth, minHeight: minHeight, idealHeight: idealHeight)
        if #available(macOS 15.0, *) {
            framed.presentationSizing(.page.fitted(horizontal: true, vertical: true))
        } else {
            framed
        }
    }

    // For a sheet whose content changes while it is open. A fitted one keeps the height it opened at and cuts off the
    // rest, its title and buttons first. A list inside needs a height of its own to stop at.
    func resizingSheet(width: CGFloat) -> some View {
        frame(width: width)
            .fixedSize(horizontal: false, vertical: true)
    }
}

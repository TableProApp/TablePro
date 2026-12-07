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

    init(primaryIsDestructive: Bool) {
        primary = primaryIsDestructive ? .none : .defaultAction
        cancel = .cancelAction
    }
}

// Every sheet: title, lead line, content, then the footer with Cancel and the primary trailing.
struct DialogScaffold<Content: View, Auxiliary: View, Actions: View>: View {
    private let title: String
    private let lead: String?
    private let content: Content
    private let auxiliary: Auxiliary
    private let actions: Actions

    init(
        _ title: String,
        lead: String? = nil,
        @ViewBuilder content: () -> Content,
        @ViewBuilder auxiliary: () -> Auxiliary,
        @ViewBuilder actions: () -> Actions
    ) {
        self.title = title
        self.lead = lead
        self.content = content()
        self.auxiliary = auxiliary()
        self.actions = actions()
    }

    var body: some View {
        VStack(alignment: .leading) {
            VStack(alignment: .leading) {
                Text(title)
                    .font(.title2.bold())
                    .accessibilityAddTraits(.isHeader)
                if let lead {
                    Text(lead)
                        .font(.title3)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            content
                .padding(.vertical)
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
        @ViewBuilder content: () -> Content,
        @ViewBuilder actions: () -> Actions
    ) {
        self.init(title, lead: lead, content: content, auxiliary: { EmptyView() }, actions: actions)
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

    // A sheet takes its content's size: fitted from macOS 15, the hosting controller's preferred size before it.
    @ViewBuilder
    func fittedSheet(minWidth: CGFloat, idealWidth: CGFloat) -> some View {
        let framed = frame(minWidth: minWidth, idealWidth: idealWidth)
        if #available(macOS 15.0, *) {
            framed.presentationSizing(.fitted)
        } else {
            framed
        }
    }

    // A tall sheet hangs below the tab bar, so in a short window its footer fell under the Dock. `.page` caps the height
    // it proposes by the presenting window: measured on macOS 27, a 640 pt sheet in a 640 pt window came out 498 pt.
    @ViewBuilder
    func windowBoundSheet(width: CGFloat, minHeight: CGFloat, idealHeight: CGFloat) -> some View {
        if #available(macOS 15.0, *) {
            frame(width: width)
                .frame(minHeight: minHeight, idealHeight: idealHeight, maxHeight: idealHeight)
                .presentationSizing(.page.fitted(horizontal: true, vertical: false))
        } else {
            frame(width: width, height: idealHeight)
        }
    }
}

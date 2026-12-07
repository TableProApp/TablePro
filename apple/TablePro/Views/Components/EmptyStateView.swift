//
//  EmptyStateView.swift
//  TablePro
//

import SwiftUI

struct EmptyStateView: View {
    let icon: String
    let title: String
    let description: String?
    let actionTitle: String?
    let actionSystemImage: String?
    let action: (() -> Void)?
    let secondaryActionTitle: String?
    let secondaryActionSystemImage: String?
    let secondaryAction: (() -> Void)?
    let footerText: String?

    init(
        icon: String,
        title: String,
        description: String? = nil,
        actionTitle: String? = nil,
        actionSystemImage: String? = nil,
        action: (() -> Void)? = nil,
        secondaryActionTitle: String? = nil,
        secondaryActionSystemImage: String? = nil,
        secondaryAction: (() -> Void)? = nil,
        footerText: String? = nil
    ) {
        self.icon = icon
        self.title = title
        self.description = description
        self.actionTitle = actionTitle
        self.actionSystemImage = actionSystemImage
        self.action = action
        self.secondaryActionTitle = secondaryActionTitle
        self.secondaryActionSystemImage = secondaryActionSystemImage
        self.secondaryAction = secondaryAction
        self.footerText = footerText
    }

    var state: PaneState {
        let primary = actionTitle.flatMap { title in
            action.map { perform in PaneAction(title, systemImage: actionSystemImage) { perform() } }
        }
        let secondary = secondaryActionTitle.flatMap { title in
            secondaryAction.map { perform in PaneAction(title, systemImage: secondaryActionSystemImage) { perform() } }
        }
        return .empty(PaneState.Empty(
            title: title,
            message: description,
            systemImage: icon,
            primary: primary,
            secondary: secondary.map { [$0] } ?? [],
            footnote: footerText
        ))
    }

    var body: some View {
        StatePane(state)
    }
}

extension EmptyStateView {
    static func foreignKeys(onAdd: @escaping () -> Void) -> EmptyStateView {
        EmptyStateView(
            icon: "link",
            title: String(localized: "No Foreign Keys Yet"),
            description: String(localized: "Click + to add a relationship between this table and another"),
            actionTitle: String(localized: "Add Foreign Key"),
            action: onAdd
        )
    }

    static func indexes(onAdd: @escaping () -> Void) -> EmptyStateView {
        EmptyStateView(
            icon: "list.bullet",
            title: String(localized: "No Indexes Defined"),
            description: String(localized: "Add indexes to improve query performance on frequently searched columns"),
            actionTitle: String(localized: "Add Index"),
            action: onAdd
        )
    }

    static func triggers() -> EmptyStateView {
        EmptyStateView(
            icon: "bolt",
            title: String(localized: "No Triggers"),
            description: String(localized: "This table has no triggers. Triggers run automatically when rows are inserted, updated, or deleted.")
        )
    }

    static func checkConstraints(onAdd: @escaping () -> Void) -> EmptyStateView {
        EmptyStateView(
            icon: "checkmark.shield",
            title: String(localized: "No Check Constraints"),
            description: String(localized: "Add validation rules to ensure data integrity"),
            actionTitle: String(localized: "Add Check Constraint"),
            action: onAdd
        )
    }

    static func columns(onAdd: @escaping () -> Void) -> EmptyStateView {
        EmptyStateView(
            icon: "tablecells",
            title: String(localized: "No Columns Defined"),
            description: String(localized: "Every table needs at least one column. Click + to get started"),
            actionTitle: String(localized: "Add Column"),
            action: onAdd
        )
    }
}

import SwiftUI
@testable import TableProMobile
import Testing
import UIKit

@MainActor
struct RowEditingControlTests {
    private static let minimumSide: CGFloat = 44

    private static func size(of view: some View) -> CGSize {
        UIHostingController(rootView: view.dynamicTypeSize(.large))
            .sizeThatFits(in: CGSize(width: CGFloat.greatestFiniteMagnitude, height: .greatestFiniteMagnitude))
    }

    @Test("The NULL button of a field is at least 44 by 44 points", arguments: [true, false])
    func nullToggleSize(isNull: Bool) {
        let size = Self.size(of: NullToggle(columnName: "name", isNull: isNull) {})

        #expect(size.width >= Self.minimumSide)
        #expect(size.height >= Self.minimumSide)
    }

    @Test("A bordered button is at least 44 by 44 points with its title and with its symbol alone")
    func borderedButtonSize() {
        let button = Button {} label: {
            Label("Commit", systemImage: TransactionIndicatorContent.commitSymbolName).touchTargetLabel()
        }
        .buttonStyle(.bordered)

        for size in [Self.size(of: button.labelStyle(.titleOnly)), Self.size(of: button.labelStyle(.iconOnly))] {
            #expect(size.width >= Self.minimumSide)
            #expect(size.height >= Self.minimumSide)
        }
    }

    @Test("VoiceOver tells one column's NULL button from another's")
    func nullToggleNamesTheColumn() {
        #expect(NullToggle.accessibilityLabel(columnName: "email")
            == String(format: String(localized: "NULL for %@"), "email"))
        #expect(NullToggle.accessibilityLabel(columnName: "email").contains("email"))
    }

    @Test("The question before a row is added names the table")
    func addRowQuestionNamesTheTable() {
        #expect(InsertRowView.confirmationTitle(table: "orders")
            == String(format: String(localized: "Add a Row to “%@”?"), "orders"))
        #expect(InsertRowView.confirmationTitle(table: "orders").contains("orders"))
    }
}

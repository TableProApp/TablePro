import SwiftUI
import TableProConnectionLibrary
@testable import TableProMobile
import TableProModels
import Testing

@MainActor
struct ConnectionListRowLayoutTests {
    private func height(_ name: String, status: ConnectionDisplayStatus, width: CGFloat) -> CGFloat {
        let connection = DatabaseConnection(name: name, type: .mysql, host: "127.0.0.1")
        let row = ConnectionListRow(
            model: ConnectionListRowModel(
                connection: connection, section: .connections, tags: [], groups: [], status: status
            ),
            isRenaming: false, onCommitRename: { _ in }, onCancelRename: {}
        )
        return UIHostingController(rootView: row).sizeThatFits(in: CGSize(width: width, height: .greatestFiniteMagnitude)).height
    }

    @Test("Connected stands beside a name that fits, and under one it would cut short")
    func stateGivesWayToTheName() {
        let name = "Chinook (sample data)"
        #expect(height(name, status: .connected, width: 500) == height(name, status: .notConnected, width: 500))
        #expect(height(name, status: .connected, width: 250) > height(name, status: .notConnected, width: 250))
    }

    @Test("A long address does not push the state off its place beside the name")
    func addressDoesNotMoveTheState() {
        #expect(height("Shop", status: .connected, width: 250) == height("Shop", status: .notConnected, width: 250))
    }
}

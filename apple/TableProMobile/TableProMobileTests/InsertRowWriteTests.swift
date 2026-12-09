import Foundation
@testable import TableProMobile
import TableProModels
import Testing

@MainActor
struct InsertRowWriteTests {
    @Test("NULL typed into a field whose type cannot hold the word inserts NULL, also where the column is NOT NULL")
    func nullWordInsertsNull() {
        let quantity = ColumnInfo(name: "qty", typeName: "INT", isNullable: false, ordinalPosition: 0)
        let born = ColumnInfo(name: "born", typeName: "DATE", ordinalPosition: 1)
        let status = ColumnInfo(name: "status", typeName: "USER-DEFINED", ordinalPosition: 2, allowedValues: ["open"])

        #expect(InsertRowView.written(.text("NULL"), in: quantity) == .null)
        #expect(InsertRowView.written(.text(" null "), in: born) == .null)
        #expect(InsertRowView.written(.text("NULL"), in: status) == .null)
    }

    @Test("A text field keeps the word NULL, and other values pass through")
    func otherValuesPassThrough() {
        let name = ColumnInfo(name: "name", typeName: "VARCHAR(10)", ordinalPosition: 0)
        let quantity = ColumnInfo(name: "qty", typeName: "INT", ordinalPosition: 1)

        #expect(InsertRowView.written(.text("NULL"), in: name) == .text("NULL"))
        #expect(InsertRowView.written(.text("5"), in: quantity) == .text("5"))
        #expect(InsertRowView.written(.text("NULL"), in: nil) == .text("NULL"))
    }
}

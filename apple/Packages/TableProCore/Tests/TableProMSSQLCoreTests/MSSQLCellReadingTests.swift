import Foundation
import Testing

@testable import TableProMSSQLCore

@Suite("MSSQL cell reading")
struct MSSQLCellReadingTests {
    @Test("An empty string is a value, not NULL", arguments: [MSSQLColumnType.char, .varchar, .text, .nvarchar, .ntext])
    func emptyStringIsText(type: MSSQLColumnType) {
        #expect(MSSQLCellReading(type: type, hasData: true, length: 0) == .emptyText)
    }

    @Test("An empty binary value is bytes, not NULL", arguments: [MSSQLColumnType.binary, .varbinary, .image])
    func emptyBinaryIsBytes(type: MSSQLColumnType) {
        #expect(MSSQLCellReading(type: type, hasData: true, length: 0) == .bytes)
    }

    @Test("Only a missing pointer is NULL", arguments: [MSSQLColumnType.varchar, .varbinary, .bit, .int, .sqlVariant])
    func missingPointerIsNull(type: MSSQLColumnType) {
        #expect(MSSQLCellReading(type: type, hasData: false, length: 0) == .null)
    }

    @Test("A value with content is read as text")
    func valueIsText() {
        #expect(MSSQLCellReading(type: .varchar, hasData: true, length: 3) == .text)
        #expect(MSSQLCellReading(type: .bit, hasData: true, length: 1) == .text)
        #expect(MSSQLCellReading(type: .dateTimeOffset, hasData: true, length: 16) == .text)
    }

    @Test("A sql_variant's own bytes never reach a conversion")
    func variantBytesAreNotConverted() {
        #expect(MSSQLCellReading(type: .sqlVariant, hasData: true, length: 24) == .null)
        #expect(MSSQLCellReading(type: .sqlVariant, hasData: true, length: 0) == .null)
    }

    @Test("A sql_variant reads as the value it holds")
    func variantReadsItsValue() {
        #expect(MSSQLCellReading(variantHolding: .int, length: 4) == .text)
        #expect(MSSQLCellReading(variantHolding: .char, length: 5) == .text)
        #expect(MSSQLCellReading(variantHolding: .decimal, length: 5) == .text)
        #expect(MSSQLCellReading(variantHolding: .binary, length: 4) == .bytes)
    }

    @Test("A sql_variant holding an empty value is that value, though it has no pointer")
    func emptyVariantIsAValue() {
        #expect(MSSQLCellReading(variantHolding: .char, length: 0) == .emptyText)
        #expect(MSSQLCellReading(variantHolding: .binary, length: 0) == .bytes)
    }

    @Test("A sql_variant with no type for the row is NULL")
    func variantWithoutTypeIsNull() {
        #expect(MSSQLCellReading(variantHolding: nil, length: 0) == .null)
    }
}

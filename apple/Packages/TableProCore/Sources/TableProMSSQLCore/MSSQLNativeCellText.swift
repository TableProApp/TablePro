import Foundation

// db-lib converts every char and nchar cell to the login's charset, UTF-8, except one under a *_UTF8 collation,
// whose bytes arrive as the server stored them, unvalidated. A byte that is not UTF-8 reads as U+FFFD, as the
// server's own nvarchar cast reads it. Integers and bits are spelled as dbconvert spells them; any other type, or a
// length that is not the type's own, answers nil and goes to dbconvert.
public enum MSSQLNativeCellText {
    public static func text(_ bytes: UnsafeRawBufferPointer, type: MSSQLColumnType) -> String? {
        if type.isNarrowString || type.isUnicodeString {
            return String(decoding: bytes, as: UTF8.self) // swiftlint:disable:this optional_data_string_conversion
        }
        guard let base = bytes.baseAddress else { return nil }
        switch type {
        case .tinyInt where bytes.count == 1:
            return String(base.load(as: UInt8.self))
        case .smallInt where bytes.count == 2:
            return String(base.loadUnaligned(as: Int16.self))
        case .int where bytes.count == 4:
            return String(base.loadUnaligned(as: Int32.self))
        case .bigInt where bytes.count == 8:
            return String(base.loadUnaligned(as: Int64.self))
        case .bit where bytes.count == 1:
            return base.load(as: UInt8.self) == 0 ? "0" : "1"
        default:
            return nil
        }
    }
}

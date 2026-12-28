import CMariaDB
import Foundation
import TableProMySQLCore
import TableProPluginKit
import TableProSQLQuoting

// A result as the app shows it. A read the app builds selects each FLOAT a second time as a DOUBLE, since the text
// protocol cuts the FLOAT to six digits. Those columns end here: their values go into the ones they are named after.
nonisolated struct MySQLResultReader {
    private struct WholeFloat {
        let source: Int
        let zerofillWidth: Int
    }

    let columns: MySQLResultColumns
    private let encoding: MySQLConnectionEncoding
    private let wholeFloats: [Int: WholeFloat]

    init(
        fields: UnsafeMutablePointer<MYSQL_FIELD>?,
        count: Int,
        encoding: MySQLConnectionEncoding,
        binaryStringsAreText: Bool
    ) {
        self.encoding = encoding
        // A typed query can end in such an alias too, which stays unless the column it is named after is there.
        var names: Set<CatalogName> = []
        if let fields {
            for index in 0 ..< count {
                guard let name = MariaDBCharacterSet.decodedName(of: fields[index], encoding: encoding) else { continue }
                names.insert(CatalogName(name))
            }
        }
        var shown = count
        var sources: [CatalogName: Int] = [:]
        // Only an expression names no table, so a table's own column of such a name stays.
        while let fields, shown > 0, fields[shown - 1].type == MYSQL_TYPE_DOUBLE, fields[shown - 1].org_table_length == 0,
              let name = MariaDBCharacterSet.decodedName(of: fields[shown - 1], encoding: encoding),
              let column = MySQLFloatColumn.column(ofWideName: name), names.contains(CatalogName(column)) {
            shown -= 1
            sources[CatalogName(column)] = shown
        }
        columns = MariaDBCharacterSet.describeColumns(
            of: fields, count: shown, encoding: encoding, binaryStringsAreText: binaryStringsAreText
        )
        var wholeFloats: [Int: WholeFloat] = [:]
        if !sources.isEmpty {
            let bound = MariaDBCharacterSet.describeColumns(of: fields, count: shown, encoding: encoding, bindsFloats: true)
            for (index, decoding) in bound.decodings.enumerated() {
                guard case .float(let zerofillWidth) = decoding, let source = sources[CatalogName(bound.names[index])] else {
                    continue
                }
                wholeFloats[index] = WholeFloat(source: source, zerofillWidth: zerofillWidth)
            }
        }
        self.wholeFloats = wholeFloats
    }

    func row(_ value: (Int) -> UnsafeRawBufferPointer?) -> [PluginCellValue] {
        var cells = columns.row(encoding: encoding, value: value)
        for (index, float) in wholeFloats {
            // A zero is already whole, and adding to the FLOAT -0 lost its sign.
            guard let bytes = value(float.source), let whole = Float(String(decoding: bytes, as: UTF8.self)), whole != 0 else {
                continue
            }
            cells[index] = .text(MySQLFloatText.text(of: whole, zerofillWidth: float.zerofillWidth))
        }
        return cells
    }
}

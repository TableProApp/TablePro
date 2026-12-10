//
//  PluginCellValue+EnteredText.swift
//  TablePro
//

import Foundation
import TableProPluginKit

internal extension PluginCellValue {
    // Writing '' for a cleared `deleted_at` turned it into `0000-00-00 00:00:00` on MySQL, so the row still read as
    // deleted. A text column keeps '' and the word NULL, which are real values there.
    static func entered(_ text: String?, columnType: ColumnType?) -> PluginCellValue {
        guard let text else { return .null }
        guard let columnType, columnType.readsAsNull(text) else { return .text(text) }
        return .null
    }
}

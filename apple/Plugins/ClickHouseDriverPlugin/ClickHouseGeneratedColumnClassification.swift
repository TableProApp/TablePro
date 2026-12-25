//
//  ClickHouseGeneratedColumnClassification.swift
//  ClickHouseDriverPlugin
//

import Foundation
import TableProPluginKit

/// ClickHouse reports how a column gets its value in `system.columns.default_kind`.
/// MATERIALIZED and ALIAS columns are computed by the server and reject a written
/// value, so they must stay out of any INSERT. DEFAULT columns take a default when
/// omitted but remain insertable, as EPHEMERAL columns do, and an ordinary column reports an empty kind.
nonisolated internal func clickhouseColumnIsGenerated(defaultKind: String?) -> Bool {
    switch ClickHouseColumnValue.kind(of: defaultKind) {
    case .stored, .virtual: true
    default: false
    }
}

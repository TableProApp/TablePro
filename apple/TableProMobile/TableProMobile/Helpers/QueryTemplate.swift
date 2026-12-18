import Foundation
import TableProModels
import TableProOracleCore

nonisolated enum QueryTemplate {
    static let selectAllRowLimit = 100

    // `oracleRelease`: the connected server's, so the text runs there as inserted.
    static func selectAll(
        table: String, schema: String?, type: DatabaseType, oracleRelease: OracleServerRelease? = nil
    ) -> String? {
        guard type.speaksSQL else { return nil }
        return SQLBuilder.buildSelect(
            table: table, schema: schema, type: type, oracleRelease: oracleRelease, limit: selectAllRowLimit, offset: 0
        )
    }
}

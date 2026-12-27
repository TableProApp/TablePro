import TableProPluginKit

// The DBMS_OUTPUT lines the core read after each statement, until the host asks for them.
nonisolated struct OracleServerOutputBuffer: Sendable {
    static let lineLimit = 10_000

    private var lines: [String] = []
    private var isTruncated = false

    mutating func append(_ report: OracleRunReport) {
        let room = Self.lineLimit - lines.count
        lines += report.output.prefix(room)
        if report.outputIsTruncated || report.output.count > room { isTruncated = true }
    }

    mutating func drain() -> PluginServerOutput {
        defer { self = OracleServerOutputBuffer() }
        return PluginServerOutput(lines: lines, isTruncated: isTruncated)
    }
}

import Foundation

nonisolated public enum RedisRangePieces {
    // LRANGE or an index ZRANGE has a leading run of its own only from a start >= 0 to -1 or to a stop >= start. Any
    // other range needs the length first, which another command reads at another moment.
    public static func hasLeadingRuns(start: Int, stop: Int) -> Bool {
        start >= 0 && (stop == -1 || stop >= start)
    }

    // The stop that names the first `count` elements of such a range, or nil once `count` covers it.
    public static func leadingStop(start: Int, stop: Int, count: Int) -> Int? {
        let (last, overflowed) = start.addingReportingOverflow(max(count, 1) - 1)
        guard !overflowed, stop == -1 || last < stop else { return nil }
        return last
    }

    // An exclusive XRANGE start needs Redis 6.2, so the next piece starts at the smallest ID after the last one.
    public static func streamID(after id: String) -> String? {
        let parts = id.split(separator: "-", omittingEmptySubsequences: false)
        guard parts.count == 2, let milliseconds = UInt64(parts[0]), let sequence = UInt64(parts[1]) else {
            return nil
        }
        if sequence < .max { return "\(milliseconds)-\(sequence + 1)" }
        guard milliseconds < .max else { return nil }
        return "\(milliseconds + 1)-0"
    }
}

import Foundation

nonisolated public enum RedisRangePieces {
    // The positions LRANGE or an index ZRANGE covers, indices read as Redis reads them; nil when it covers none.
    public static func positions(start: Int, stop: Int, length: Int) -> ClosedRange<Int>? {
        guard length > 0 else { return nil }
        let first = start < 0 ? max(0, length + start) : start
        let last = stop < 0 ? length + stop : min(stop, length - 1)
        guard first < length, first <= last else { return nil }
        return first ... last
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

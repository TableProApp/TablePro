// The ListOffsets request body from v0 to v7, for any number of partitions of one topic.
public enum KafkaListOffsetsWire {
    // From v4 the broker refuses a partition whose leader is at another epoch than the one in `leaderEpochs`.
    public static func writeRequest(
        into writer: inout KafkaProtocolWriter,
        version: Int16,
        flexible: Bool,
        topic: String,
        partitions: [Int32],
        timestamp: Int64,
        leaderEpochs: [Int32: Int32] = [:]
    ) {
        writer.int32(-1)                                       // replicaId: -1 means "a consumer"
        // read_committed, matching Fetch. Reading uncommitted here returns the high watermark while the fetch stops at
        // the last stable offset, so an open transaction makes every page look permanently short of its own end.
        if version >= 2 { writer.int8(1) }
        if flexible {
            writer.compactArrayCount(1)
            writer.compactString(topic)
            writer.compactArrayCount(partitions.count)
        } else {
            writer.legacyArrayCount(1)
            writer.legacyString(topic)
            writer.legacyArrayCount(partitions.count)
        }
        for partition in partitions {
            writer.int32(partition)
            if version >= 4 { writer.int32(leaderEpochs[partition] ?? -1) }
            writer.int64(timestamp)
            if version == 0 { writer.int32(1) }                // maxNumOffsets, v0 only
            if flexible { writer.emptyTaggedFields() }
        }
        if flexible {
            writer.emptyTaggedFields()
            writer.emptyTaggedFields()
        }
    }
}

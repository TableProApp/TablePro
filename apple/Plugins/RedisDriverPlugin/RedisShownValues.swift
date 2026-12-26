import Foundation
import TableProPluginKit
import TableProRedisCore

// Why the text the grid shows for a key is not the key's value, so a new row holding it would store something else.
enum RedisShownLoss: Sendable, Equatable {
    case part
    case binaryEntries

    init?(showing content: RedisKeyContents) {
        guard let preview = content.preview else { return nil }
        let entries: [RedisReply]
        let repliesPerEntry: Int
        switch content.kind {
        case .stream:
            return nil
        case .string:
            guard let byteLimit = content.stringByteLimit else { return nil }
            let shownByteCount: Int
            switch preview {
            case .string(let text): shownByteCount = text.utf8.count
            case .data(let bytes): shownByteCount = bytes.count
            default: return nil
            }
            guard RedisStringPreview.isShortened(
                length: content.length, shownByteCount: shownByteCount, byteLimit: byteLimit
            ) else { return nil }
            self = .part
            return
        case .list:
            (entries, repliesPerEntry) = (preview.arrayValue ?? [], 1)
        case .zset:
            (entries, repliesPerEntry) = (preview.arrayValue ?? [], 2)
        case .set:
            (entries, repliesPerEntry) = (preview.scannedElements, 1)
        case .hash:
            (entries, repliesPerEntry) = (preview.scannedElements, 2)
        }
        let shownCount = entries.count / repliesPerEntry
        if content.length.map({ $0 > shownCount }) ?? (shownCount >= RedisKeySummary.collectionPreviewLimit) {
            self = .part
        } else if entries.contains(where: \.isShownAsBase64) {
            self = .binaryEntries
        } else {
            return nil
        }
    }

    var refusalReason: String {
        switch self {
        case .part:
            return String(
                localized: "This row holds only the part of a value the grid shows, so adding it would store that part. Add the key with a command in the query editor."
            )
        case .binaryEntries:
            return String(
                localized: "This row holds binary entries the grid shows as Base64, so adding it would store that text. Copy the key with a command in the query editor."
            )
        }
    }
}

// A duplicated row reaches the driver as its cells alone, with nothing of the key it was copied from, so the values a
// browse showed with a loss are remembered here by hash. Past the limit it starts over from the latest browse.
final class RedisShownValues: @unchecked Sendable {
    private struct Shown: Hashable {
        let typeName: String
        let cell: PluginCellValue
    }

    static let limit = 100_000

    private let lock = NSLock()
    private var losses: [Int: RedisShownLoss] = [:]

    func remember(_ loss: RedisShownLoss, showing cell: PluginCellValue, of kind: RedisKeyKind) {
        let key = Shown(typeName: kind.rawValue, cell: cell).hashValue
        lock.withLock {
            if losses.count >= Self.limit { losses.removeAll() }
            losses[key] = loss
        }
    }

    // A new row with no type is written as a string.
    func loss(of cell: PluginCellValue, typeName: String) -> RedisShownLoss? {
        let key = Shown(typeName: typeName.isEmpty ? RedisKeyKind.string.rawValue : typeName, cell: cell).hashValue
        return lock.withLock { losses[key] }
    }
}

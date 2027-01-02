@testable import TableProMobile
import TableProModels
import Testing

struct SharedRowKeyUnreadableTests {
    @Test("A SQL Server key holding U+FFFD is refused before the write")
    func replacementCharacterKeyIsRefused() {
        let error = SharedRowKey.unreadableKeyError(key: [("id", "1"), ("code", "a\u{FFFD}")], columns: [], type: .mssql)

        #expect(error?.message.contains("code") == true)
    }

    private let d1Columns = [
        ColumnInfo(name: "tenant", typeName: "TEXT", isPrimaryKey: true, ordinalPosition: 0),
        ColumnInfo(name: "id", typeName: "INTEGER", isPrimaryKey: true, ordinalPosition: 1)
    ]

    @Test("A D1 key with a part that arrived rounded is refused before the write")
    func roundedKeyIsRefused() {
        let error = SharedRowKey.unreadableKeyError(
            key: [("tenant", "a"), ("id", D1RoundedIntegers.roundedMark + "9007199254740992")],
            columns: d1Columns, type: .cloudflareD1
        )

        #expect(error?.message.contains("id") == true)
    }

    @Test("A D1 text key that starts with ≈ and a large key with every digit go on to the write")
    func realKeysPass() {
        let keys: [[(column: String, value: String)]] = [
            [("tenant", "≈9007199254740992"), ("id", "1")], [("tenant", "≈5"), ("id", "9007199254740993")]
        ]
        for key in keys {
            #expect(SharedRowKey.unreadableKeyError(key: key, columns: d1Columns, type: .cloudflareD1) == nil)
        }
        #expect(SharedRowKey.unreadableKeyError(key: [("x", "≈5")], columns: [], type: .cloudflareD1) == nil)
    }

    @Test("Readable keys, and other engines, go on to the write")
    func otherKeysPass() {
        #expect(SharedRowKey.unreadableKeyError(key: [("code", "清水?")], columns: [], type: .mssql) == nil)
        #expect(SharedRowKey.unreadableKeyError(key: [("code", "a\u{FFFD}")], columns: [], type: .postgresql) == nil)
    }
}

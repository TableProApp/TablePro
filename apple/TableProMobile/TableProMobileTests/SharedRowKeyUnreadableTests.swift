@testable import TableProMobile
import TableProModels
import Testing

struct SharedRowKeyUnreadableTests {
    @Test("A SQL Server key holding U+FFFD is refused before the write")
    func replacementCharacterKeyIsRefused() {
        let error = SharedRowKey.unreadableKeyError(key: [("id", "1"), ("code", "a\u{FFFD}")], type: .mssql)

        #expect(error?.message.contains("code") == true)
    }

    @Test("Readable keys, and other engines, go on to the write")
    func otherKeysPass() {
        #expect(SharedRowKey.unreadableKeyError(key: [("code", "清水?")], type: .mssql) == nil)
        #expect(SharedRowKey.unreadableKeyError(key: [("code", "a\u{FFFD}")], type: .postgresql) == nil)
    }
}

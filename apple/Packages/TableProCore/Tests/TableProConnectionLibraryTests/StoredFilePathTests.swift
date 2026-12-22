import TableProConnectionLibrary
import Testing

private let documents = "/var/mobile/Containers/Data/Application/0F6B7D1E-2C4A-4B8E-9D3F-5A6B7C8D9E0F/Documents"

struct StoredFilePathTests {
    @Test("The private prefix does not make another file")
    func privatePrefixNamesTheSameFile() {
        #expect(StoredFilePath.namesSameFile("/private\(documents)/cube.duckdb", "\(documents)/cube.duckdb"))
        #expect(StoredFilePath.namesSameFile("/private/tmp/cube.duckdb", "/tmp/cube.duckdb"))
        #expect(!StoredFilePath.namesSameFile("\(documents)/cube.duckdb", "\(documents)/other.duckdb"))
        #expect(!StoredFilePath.namesSameFile("\(documents)/cube.duckdb", ""))
        #expect(!StoredFilePath.namesSameFile("/private/varied/cube.duckdb", "/varied/cube.duckdb"))
    }

    @Test("A relative path, or one spelled with other characters, is another file")
    func sameFileNeedsTheSameBytes() {
        let absolute = "\(documents)/cube.duckdb"
        #expect(!StoredFilePath.namesSameFile(absolute, String(absolute.dropFirst())))
        #expect(!StoredFilePath.namesSameFile(String(absolute.dropFirst()), String(absolute.dropFirst())))
        #expect(!StoredFilePath.namesSameFile("/data/caf\u{E9}.duckdb", "/data/cafe\u{301}.duckdb"))
        #expect(StoredFilePath.namesSameFile("/data/cafe\u{301}.duckdb", "/data/cafe\u{301}.duckdb"))
    }

    @Test("Stored text compares by bytes, the alias included")
    func sameTextIsBytes() {
        #expect(StoredFilePath.sameText("/data/caf\u{E9}.duckdb", "/data/caf\u{E9}.duckdb"))
        #expect(!StoredFilePath.sameText("/data/caf\u{E9}.duckdb", "/data/cafe\u{301}.duckdb"))
        #expect(!StoredFilePath.sameText("/private/tmp/cube.duckdb", "/tmp/cube.duckdb"))
        #expect(StoredFilePath.sameText(nil, nil))
        #expect(!StoredFilePath.sameText(nil, ""))
    }

    @Test("Fields differ when one value is spelled with other bytes")
    func fieldsCompareByBytes() {
        let composed = ["duckdbFilePath": "/data/caf\u{E9}.duckdb", "duckdbMode": "local"]
        var decomposed = composed
        decomposed["duckdbFilePath"] = "/data/cafe\u{301}.duckdb"

        #expect(composed == decomposed)
        #expect(!StoredFilePath.sameText(composed, decomposed))
        #expect(StoredFilePath.sameText(composed, composed))
        #expect(!StoredFilePath.sameText(composed, composed.merging(["extra": ""]) { $1 }))
    }
}

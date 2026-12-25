#if os(iOS)
import SQLite3
#else
import CSQLite
#endif

// The Mac's SQLite is SQLCipher, which holds temporary data in memory so nothing it decrypts reaches the disk. A file
// that is not encrypted has nothing to protect, and a VACUUM or a large sort of it can need more memory than there is.
public enum SQLiteTemporaryStorage {
    public static func keepOnDisk(_ db: OpaquePointer) {
        sqlite3_exec(db, "PRAGMA temp_store = FILE", nil, nil, nil)
    }
}

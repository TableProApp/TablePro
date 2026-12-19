import Foundation

// `table` arrives qualified and quoted, `columns` quoted, `values` as SQL: a placeholder, an expression or DEFAULT.
public enum DamengRowWriteStatements {
    // Measured on DM8 8.1: `=` on BLOB, IMAGE or LONGVARBINARY fails with -6105, `TEXT = ?` and `CLOB = ?` with -6108
    // whatever the value, and `LONGVARCHAR = ?` misses a stored ''. NCLOB is stored as TEXT.
    private static let largeObjectTypes: Set<String> = [
        "BFILE", "BLOB", "CLOB", "IMAGE", "LONGVARBINARY", "LONGVARCHAR", "NCLOB", "TEXT"
    ]

    public static func isLargeObject(typeName: String) -> Bool {
        let base = typeName.split(separator: "(", maxSplits: 1).first.map(String.init) ?? typeName
        return largeObjectTypes.contains(base.trimmingCharacters(in: .whitespacesAndNewlines).uppercased())
    }

    // Measured on DM8 8.1: a column left out of the list takes its default, and an identity column refuses an explicit
    // DEFAULT (-2871). `DEFAULT VALUES` fails with -2723 on a table holding an identity and a defaulted column, so a row
    // with nothing to write names `defaultedColumn` when it has one.
    public static func insert(
        table: String,
        columns: [String],
        values: [String],
        defaultedColumn: String?
    ) -> String {
        guard !columns.isEmpty else {
            guard let defaultedColumn else { return "INSERT INTO \(table) DEFAULT VALUES" }
            return "INSERT INTO \(table) (\(defaultedColumn)) VALUES (DEFAULT)"
        }
        return "INSERT INTO \(table) (\(columns.joined(separator: ", "))) VALUES (\(values.joined(separator: ", ")))"
    }

    // An insert that keeps the row's identity value, which DM8 takes only under `SET IDENTITY_INSERT ... ON` (-2723).
    //
    // Measured on DM8 8.1: the setting is per session, one table at a time, survives a failed statement, a ROLLBACK and
    // a COMMIT, and does not commit an open transaction. So it is switched off inside the same block, the failure path
    // included, and -2717 (the table has no identity column) is the one error the switches pass over.
    public static func identityPreservingInsert(
        table: String,
        columns: [String],
        values: [String],
        literal: (String) -> String
    ) -> String {
        let on = literal("SET IDENTITY_INSERT \(table) ON")
        let off = literal("SET IDENTITY_INSERT \(table) OFF")
        let statement = Self.insert(table: table, columns: columns, values: values, defaultedColumn: nil)
        // The cleanup's own failure is dropped so RAISE reports the insert's.
        return """
            BEGIN
                BEGIN EXECUTE IMMEDIATE \(on); EXCEPTION WHEN OTHERS THEN IF SQLCODE <> -2717 THEN RAISE; END IF; END;
                BEGIN
                    \(statement);
                EXCEPTION WHEN OTHERS THEN
                    BEGIN EXECUTE IMMEDIATE \(off); EXCEPTION WHEN OTHERS THEN NULL; END;
                    RAISE;
                END;
                BEGIN EXECUTE IMMEDIATE \(off); EXCEPTION WHEN OTHERS THEN IF SQLCODE <> -2717 THEN RAISE; END IF; END;
            END;
            """
    }
}

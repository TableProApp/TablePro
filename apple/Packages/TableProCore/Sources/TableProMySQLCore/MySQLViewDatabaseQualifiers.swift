import Foundation

// On a session on the view's own database, `SHOW CREATE VIEW` still puts that database before a stored function the
// view was written with qualified, and MariaDB before the view's own tables once it also reads another database
// (`scripts/probes/check-mysql-view-qualifiers.sh`). Dropping it lets a restore into another database read that one.
// A body this cannot read without doubt keeps every name, under a warning line the dump carries.
nonisolated public enum MySQLViewDatabaseQualifiers {
    public static func definitionForExport(_ definition: String, view: String, database: String) -> String {
        let bytes = Array(definition.utf8)
        switch analysis(of: bytes, database: database) {
        case .unchanged:
            return definition
        case .doubtful:
            return warning(view: view, database: database) + "\n" + definition
        case .dropping(let qualifiers):
            var output: [UInt8] = []
            output.reserveCapacity(bytes.count)
            var copied = 0
            for qualifier in qualifiers {
                output += bytes[copied ..< qualifier.lowerBound]
                copied = qualifier.upperBound
            }
            return decoded(output + bytes[copied...])
        }
    }

    static func warning(view: String, database: String) -> String {
        "-- Warning: view \(lineText(view)) may still read from database \(lineText(database))"
            + " after a restore into another database"
    }

    enum Analysis: Equatable {
        case unchanged
        case doubtful
        case dropping([Range<Int>])
    }

    static func analysis(of bytes: [UInt8], database: String) -> Analysis {
        guard !database.isEmpty else { return .unchanged }
        let folded = database.lowercased()
        // The server quotes every identifier with one character, and prints every string in single quotes.
        guard let plain = tokens(bytes, ansiQuotes: false) else { return .doubtful }
        let ansiQuotes = plain.first { $0.kind == .identifier || $0.kind == .doubleQuotedString }?.kind
            == .doubleQuotedString
        guard let tokens = ansiQuotes ? tokens(bytes, ansiQuotes: true) : plain else { return .doubtful }
        return Reading(tokens: tokens, database: database, folded: folded).analysis()
    }

    // MARK: - Reading

    private struct Reading {
        let tokens: [Token]
        let database: String
        let folded: String

        func analysis() -> Analysis {
            let header = Self.header(in: tokens)
            let body = chains(from: header?.bodyStart ?? 0)
            let named = header.map { chains(in: $0.name) } ?? []

            var qualifiers: [Range<Int>] = []
            var qualifyingChains: Set<Int> = []
            var leftBare: Set<String> = []
            var isDoubtful = false
            var qualifies = false
            for (index, chain) in (named + body).enumerated() {
                let first = tokens[chain.parts[0]]
                guard chain.parts.count > 1, !chain.followsDot, matchesLoosely(first) else { continue }
                qualifies = true
                let dot = tokens[chain.parts[0] + 1]
                let second = tokens[chain.parts[1]]
                let isAdjacent = first.range.upperBound == dot.range.lowerBound
                    && dot.range.upperBound == second.range.lowerBound
                guard first.kind == .identifier, first.name.elementsEqual(database.utf8),
                      second.kind == .identifier, isAdjacent
                else {
                    isDoubtful = true
                    continue
                }
                if chain.isCall, chain.parts.count == 2, MySQLViewDatabaseQualifiers.isNativeFunction(second.name) {
                    isDoubtful = true
                }
                qualifiers.append(first.range.lowerBound ..< second.range.lowerBound)
                guard index >= named.count else { continue }
                qualifyingChains.insert(index - named.count)
                // A call never resolves to a table, so only a table's name can meet another once it is bare.
                if !chain.isCall { leftBare.insert(text(second).lowercased()) }
            }
            for token in tokens where token.kind == .executableComment && text(token).lowercased().contains(folded) {
                qualifies = true
                isDoubtful = true
            }
            guard qualifies else { return .unchanged }
            guard !isDoubtful else { return .doubtful }

            // Another database's table of that name makes the bare one ambiguous (MySQL error 1052), and a CTE or an
            // alias of that name takes it over. A column alias after AS does neither.
            for (index, chain) in body.enumerated() {
                let isQualifying = qualifyingChains.contains(index)
                let isColumnAlias = chain.parts.count == 1 && chain.followsAs
                for part in chain.parts.dropFirst(isQualifying ? 1 : 0) {
                    let token = tokens[part]
                    if matchesLoosely(token) { return .doubtful }
                    if !isQualifying, !isColumnAlias, leftBare.contains(text(token).lowercased()) { return .doubtful }
                }
            }
            return .dropping(qualifiers)
        }

        // Equal ignoring case and Unicode form, which a server may treat as the same database.
        private func matchesLoosely(_ token: Token) -> Bool {
            (token.kind == .identifier || token.kind == .word) && text(token).lowercased() == folded
        }

        private func text(_ token: Token) -> String {
            MySQLViewDatabaseQualifiers.decoded(token.name)
        }

        private func chains(from start: Int) -> [Chain] {
            chains(in: start ..< tokens.count)
        }

        // Names joined by dots; MySQL takes blanks and comments between the parts too.
        private func chains(in range: Range<Int>) -> [Chain] {
            var chains: [Chain] = []
            var index = range.lowerBound
            while index < range.upperBound {
                guard tokens[index].isName else {
                    index += 1
                    continue
                }
                let followsDot = index > range.lowerBound && tokens[index - 1].kind == .dot
                let followsAs = index > range.lowerBound && tokens[index - 1].isWord("AS")
                var parts = [index]
                index += 1
                while index + 1 < range.upperBound, tokens[index].kind == .dot, tokens[index + 1].isName {
                    parts.append(index + 1)
                    index += 2
                }
                let isCall = index < range.upperBound && tokens[index].kind == .open
                chains.append(Chain(parts: parts, followsDot: followsDot, followsAs: followsAs, isCall: isCall))
            }
            return chains
        }

        // The definer, the created name and its column list come before the body, and none of them reads a database.
        private static func header(in tokens: [Token]) -> (name: Range<Int>, bodyStart: Int)? {
            guard let view = tokens.firstIndex(where: { $0.isWord("VIEW") }) else { return nil }
            var index = view + 1
            guard index < tokens.count, tokens[index].isName else { return nil }
            let nameStart = index
            index += 1
            while index + 1 < tokens.count, tokens[index].kind == .dot, tokens[index + 1].isName {
                index += 2
            }
            let name = nameStart ..< index
            if index < tokens.count, tokens[index].kind == .open {
                var depth = 0
                while index < tokens.count {
                    if tokens[index].kind == .open { depth += 1 }
                    if tokens[index].kind == .close { depth -= 1 }
                    index += 1
                    if depth == 0 { break }
                }
            }
            guard index < tokens.count, tokens[index].isWord("AS") else { return nil }
            return (name, index + 1)
        }
    }

    private struct Chain {
        let parts: [Int]
        let followsDot: Bool
        let followsAs: Bool
        let isCall: Bool
    }

    // MARK: - Tokens

    private struct Token {
        enum Kind {
            case identifier
            case word
            case string
            case doubleQuotedString
            case executableComment
            case dot
            case open
            case close
            case other
        }

        let kind: Kind
        let range: Range<Int>
        // An identifier without its quotes and escapes, a word or a comment as written.
        var name: [UInt8] = []

        var isName: Bool { kind == .identifier || kind == .word }

        func isWord(_ word: String) -> Bool {
            kind == .word && MySQLViewDatabaseQualifiers.decoded(name).uppercased() == word
        }
    }

    // Nil when a quote or a comment is left open.
    private static func tokens(_ bytes: [UInt8], ansiQuotes: Bool) -> [Token]? {
        var tokens: [Token] = []
        var index = 0
        while index < bytes.count {
            let byte = bytes[index]
            let next = index + 1 < bytes.count ? bytes[index + 1] : nil
            if byte <= 0x20 {
                index += 1
            } else if byte == singleQuote || (byte == doubleQuote && !ansiQuotes) {
                guard let end = stringEnd(bytes, from: index) else { return nil }
                tokens.append(Token(kind: byte == singleQuote ? .string : .doubleQuotedString, range: index ..< end))
                index = end
            } else if byte == backtick || byte == doubleQuote {
                guard let (end, name) = identifierEnd(bytes, from: index) else { return nil }
                tokens.append(Token(kind: .identifier, range: index ..< end, name: name))
                index = end
            } else if byte == UInt8(ascii: "#")
                || (byte == UInt8(ascii: "-") && next == UInt8(ascii: "-") && (index + 2 >= bytes.count || bytes[index + 2] <= 0x20)) {
                while index < bytes.count, bytes[index] != UInt8(ascii: "\n") {
                    index += 1
                }
            } else if byte == UInt8(ascii: "/"), next == UInt8(ascii: "*") {
                guard let end = commentEnd(bytes, from: index + 2) else { return nil }
                let opener = bytes[(index + 2) ..< min(index + 4, bytes.count)]
                // `/*!` and MariaDB's `/*M!` run as code, and an optimizer hint names tables.
                if opener.first == UInt8(ascii: "!") || opener.first == UInt8(ascii: "+")
                    || opener.elementsEqual("M!".utf8) {
                    tokens.append(Token(kind: .executableComment, range: index ..< end, name: Array(bytes[index ..< end])))
                }
                index = end
            } else if isWordByte(byte) {
                let start = index
                while index < bytes.count, isWordByte(bytes[index]) {
                    index += 1
                }
                tokens.append(Token(kind: .word, range: start ..< index, name: Array(bytes[start ..< index])))
            } else {
                let kind: Token.Kind = switch byte {
                case UInt8(ascii: "."): .dot
                case UInt8(ascii: "("): .open
                case UInt8(ascii: ")"): .close
                default: .other
                }
                tokens.append(Token(kind: kind, range: index ..< index + 1))
                index += 1
            }
        }
        return tokens
    }

    private static let singleQuote = UInt8(ascii: "'")
    private static let doubleQuote = UInt8(ascii: "\"")
    private static let backtick = UInt8(ascii: "`")

    // The server prints a view's strings with backslash escapes whatever the session's mode (measured).
    private static func stringEnd(_ bytes: [UInt8], from start: Int) -> Int? {
        let quote = bytes[start]
        var index = start + 1
        while index < bytes.count {
            if bytes[index] == UInt8(ascii: "\\") {
                index += 2
            } else if bytes[index] == quote {
                guard index + 1 < bytes.count, bytes[index + 1] == quote else { return index + 1 }
                index += 2
            } else {
                index += 1
            }
        }
        return nil
    }

    private static func identifierEnd(_ bytes: [UInt8], from start: Int) -> (end: Int, name: [UInt8])? {
        let quote = bytes[start]
        var name: [UInt8] = []
        var index = start + 1
        while index < bytes.count {
            if bytes[index] == quote {
                guard index + 1 < bytes.count, bytes[index + 1] == quote else { return (index + 1, name) }
                index += 1
            }
            name.append(bytes[index])
            index += 1
        }
        return nil
    }

    private static func commentEnd(_ bytes: [UInt8], from start: Int) -> Int? {
        var index = start
        while index + 1 < bytes.count {
            if bytes[index] == UInt8(ascii: "*"), bytes[index + 1] == UInt8(ascii: "/") { return index + 2 }
            index += 1
        }
        return nil
    }

    // MySQL takes any byte above ASCII in an unquoted name.
    private static func isWordByte(_ byte: UInt8) -> Bool {
        switch byte {
        case UInt8(ascii: "a")...UInt8(ascii: "z"), UInt8(ascii: "A")...UInt8(ascii: "Z"),
             UInt8(ascii: "0")...UInt8(ascii: "9"), UInt8(ascii: "_"), UInt8(ascii: "$"), 0x80...:
            true
        default:
            false
        }
    }

    // Every cut falls on an ASCII byte of a Swift string's UTF-8, so there is never anything to repair.
    private static func decoded(_ bytes: some Collection<UInt8>) -> String {
        String(decoding: bytes, as: UTF8.self) // swiftlint:disable:this optional_data_string_conversion
    }

    private static func lineText(_ text: String) -> String {
        var line = String.UnicodeScalarView()
        for scalar in text.unicodeScalars {
            switch scalar.value {
            case 0..<0x20, 0x7F, 0x85, 0x2028, 0x2029:
                line.append(" ")
            default:
                line.append(scalar)
            }
        }
        return String(line)
    }

    // MARK: - Native functions

    static func isNativeFunction(_ name: [UInt8]) -> Bool {
        nativeFunctions.contains(decoded(name).uppercased())
    }

    // A quoted call of one of these runs the server's own function, not the database's, on MySQL 8.4.13 or MariaDB
    // 11.4.14: each name `PREPARE s FROM 'SELECT \`name\`()'` did not look up as a stored function.
    private static let nativeFunctions: Set<String> = Set("""
        ABS ACOS ADD_MONTHS ADDTIME AES_DECRYPT AES_ENCRYPT ANY_VALUE AREA ASBINARY ASIN ASTEXT ASWKB ASWKT ATAN ATAN2
        BENCHMARK BIN BIN_TO_UUID BINLOG_GTID_POS BIT_COUNT BIT_LENGTH BOUNDARY BUFFER CAN_ACCESS_COLUMN
        CAN_ACCESS_DATABASE CAN_ACCESS_TABLE CAN_ACCESS_USER CAN_ACCESS_VIEW CEIL CEILING CENTROID CHAR_LENGTH
        CHARACTER_LENGTH CHR COALESCE COERCIBILITY COLLATION COLUMN_CHECK COLUMN_EXISTS COLUMN_JSON COLUMN_LIST
        COMPRESS CONCAT CONCAT_OPERATOR_ORACLE CONCAT_WS CONNECTION_ID CONTAINS CONV CONVERT_TZ CONVEXHULL COS COT
        CRC32 CRC32C CROSSES CURRENT_ROLE DATABASE DATE_FORMAT DATEDIFF DAYNAME DAYOFMONTH DAYOFWEEK DAYOFYEAR DECODE
        DECODE_HISTOGRAM DECODE_ORACLE DEGREES DES_DECRYPT DES_ENCRYPT DIMENSION DISJOINT ELT ENCODE ENCRYPT ENDPOINT
        ENVELOPE EQUALS EXP EXPORT_SET EXTERIORRING EXTRACTVALUE FIELD FIND_IN_SET FLOOR FORMAT FORMAT_BYTES
        FORMAT_PICO_TIME FOUND_ROWS FROM_BASE64 FROM_DAYS FROM_UNIXTIME GEOMCOLLFROMTEXT GEOMCOLLFROMWKB
        GEOMETRYCOLLECTIONFROMTEXT GEOMETRYCOLLECTIONFROMWKB GEOMETRYFROMTEXT GEOMETRYFROMWKB GEOMETRYN GEOMETRYTYPE
        GEOMFROMTEXT GEOMFROMWKB GET_DD_COLUMN_PRIVILEGES GET_DD_CREATE_OPTIONS GET_DD_INDEX_SUB_PART_LENGTH GET_LOCK
        GLENGTH GREATEST GTID_SUBSET GTID_SUBTRACT HEX ICU_VERSION IFNULL INET_ATON INET_NTOA INET6_ATON INET6_NTOA
        INSTR INTERIORRINGN INTERNAL_AUTO_INCREMENT INTERNAL_AVG_ROW_LENGTH INTERNAL_CHECK_TIME INTERNAL_CHECKSUM
        INTERNAL_DATA_FREE INTERNAL_DATA_LENGTH INTERNAL_DD_CHAR_LENGTH INTERNAL_GET_COMMENT_OR_ERROR
        INTERNAL_GET_ENABLED_ROLE_JSON INTERNAL_GET_HOSTNAME INTERNAL_GET_USERNAME INTERNAL_GET_VIEW_WARNING_OR_ERROR
        INTERNAL_INDEX_COLUMN_CARDINALITY INTERNAL_INDEX_LENGTH INTERNAL_IS_ENABLED_ROLE INTERNAL_IS_MANDATORY_ROLE
        INTERNAL_KEYS_DISABLED INTERNAL_MAX_DATA_LENGTH INTERNAL_TABLE_ROWS INTERNAL_UPDATE_TIME INTERSECTS
        IS_FREE_LOCK IS_IPV4 IS_IPV4_COMPAT IS_IPV4_MAPPED IS_IPV6 IS_USED_LOCK IS_UUID IS_VISIBLE_DD_OBJECT ISCLOSED
        ISEMPTY ISNULL ISRING ISSIMPLE JSON_ARRAY JSON_ARRAY_APPEND JSON_ARRAY_INSERT JSON_ARRAY_INTERSECT JSON_COMPACT
        JSON_CONTAINS JSON_CONTAINS_PATH JSON_DEPTH JSON_DETAILED JSON_EQUALS JSON_EXISTS JSON_EXTRACT JSON_INSERT
        JSON_KEY_VALUE JSON_KEYS JSON_LENGTH JSON_LOOSE JSON_MERGE JSON_MERGE_PATCH JSON_MERGE_PRESERVE JSON_NORMALIZE
        JSON_OBJECT JSON_OBJECT_FILTER_KEYS JSON_OBJECT_TO_ARRAY JSON_OVERLAPS JSON_PRETTY JSON_QUERY JSON_QUOTE
        JSON_REMOVE JSON_REPLACE JSON_SCHEMA_VALID JSON_SCHEMA_VALIDATION_REPORT JSON_SEARCH JSON_SET JSON_STORAGE_FREE
        JSON_STORAGE_SIZE JSON_TYPE JSON_UNQUOTE JSON_VALID JSON_VALUE KDF LAST_DAY LAST_INSERT_ID LCASE LEAST LENGTH
        LENGTHB LINEFROMTEXT LINEFROMWKB LINESTRINGFROMTEXT LINESTRINGFROMWKB LN LOAD_FILE LOCATE LOG LOG10 LOG2 LOWER
        LPAD LPAD_ORACLE LTRIM LTRIM_ORACLE MAKE_SET MAKEDATE MAKETIME MASTER_GTID_WAIT MASTER_POS_WAIT MBRCONTAINS
        MBRCOVEREDBY MBRCOVERS MBRDISJOINT MBREQUAL MBREQUALS MBRINTERSECTS MBROVERLAPS MBRTOUCHES MBRWITHIN MD5
        MICROSECOND MLINEFROMTEXT MLINEFROMWKB MOD MONTHNAME MPOINTFROMTEXT MPOINTFROMWKB MPOLYFROMTEXT MPOLYFROMWKB
        MULTILINESTRINGFROMTEXT MULTILINESTRINGFROMWKB MULTIPOINTFROMTEXT MULTIPOINTFROMWKB MULTIPOLYGONFROMTEXT
        MULTIPOLYGONFROMWKB NAME_CONST NATURAL_SORT_KEY NULLIF NUMGEOMETRIES NUMINTERIORRINGS NUMPOINTS NVL NVL2 OCT
        OCTET_LENGTH OLD_PASSWORD ORD OVERLAPS PASSWORD PERIOD_ADD PERIOD_DIFF PI POINTFROMTEXT POINTFROMWKB POINTN
        POINTONSURFACE POLYFROMTEXT POLYFROMWKB POLYGONFROMTEXT POLYGONFROMWKB POW POWER PS_CURRENT_THREAD_ID
        PS_THREAD_ID QUARTER QUOTE RADIANS RAND RANDOM_BYTES REGEXP_INSTR REGEXP_LIKE REGEXP_REPLACE REGEXP_SUBSTR
        RELEASE_ALL_LOCKS RELEASE_LOCK REPLACE_ORACLE REVERSE ROLES_GRAPHML ROUND ROW_COUNT RPAD RPAD_ORACLE RTRIM
        RTRIM_ORACLE SCHEMA SCHEMAS SEC_TO_TIME SFORMAT SHA SHA1 SHA2 SIGN SIN SLEEP SOUNDEX SOURCE_POS_WAIT SPACE SQRT
        SRID ST_AREA ST_ASBINARY ST_ASGEOJSON ST_ASTEXT ST_ASWKB ST_ASWKT ST_BOUNDARY ST_BUFFER ST_BUFFER_STRATEGY
        ST_CENTROID ST_CONTAINS ST_CONVEXHULL ST_CROSSES ST_DIFFERENCE ST_DIMENSION ST_DISJOINT ST_DISTANCE
        ST_DISTANCE_SPHERE ST_ENDPOINT ST_ENVELOPE ST_EQUALS ST_EXTERIORRING ST_FRECHETDISTANCE ST_GEOHASH
        ST_GEOMCOLLFROMTEXT ST_GEOMCOLLFROMWKB ST_GEOMETRYCOLLECTIONFROMTEXT ST_GEOMETRYCOLLECTIONFROMWKB
        ST_GEOMETRYFROMTEXT ST_GEOMETRYFROMWKB ST_GEOMETRYN ST_GEOMETRYTYPE ST_GEOMFROMGEOJSON ST_GEOMFROMTEXT
        ST_GEOMFROMWKB ST_HAUSDORFFDISTANCE ST_INTERIORRINGN ST_INTERSECTION ST_INTERSECTS ST_ISCLOSED ST_ISEMPTY
        ST_ISRING ST_ISSIMPLE ST_ISVALID ST_LATFROMGEOHASH ST_LATITUDE ST_LENGTH ST_LINEFROMTEXT ST_LINEFROMWKB
        ST_LINEINTERPOLATEPOINT ST_LINEINTERPOLATEPOINTS ST_LINESTRINGFROMTEXT ST_LINESTRINGFROMWKB ST_LONGFROMGEOHASH
        ST_LONGITUDE ST_MAKEENVELOPE ST_MLINEFROMTEXT ST_MLINEFROMWKB ST_MPOINTFROMTEXT ST_MPOINTFROMWKB
        ST_MPOLYFROMTEXT ST_MPOLYFROMWKB ST_MULTILINESTRINGFROMTEXT ST_MULTIPOINTFROMTEXT ST_MULTIPOINTFROMWKB
        ST_MULTIPOLYGONFROMTEXT ST_MULTIPOLYGONFROMWKB ST_NUMGEOMETRIES ST_NUMINTERIORRINGS ST_NUMPOINTS ST_OVERLAPS
        ST_POINTATDISTANCE ST_POINTFROMGEOHASH ST_POINTFROMTEXT ST_POINTFROMWKB ST_POINTN ST_POINTONSURFACE
        ST_POLYFROMTEXT ST_POLYFROMWKB ST_POLYGONFROMTEXT ST_POLYGONFROMWKB ST_RELATE ST_SIMPLIFY ST_SRID ST_STARTPOINT
        ST_SWAPXY ST_SYMDIFFERENCE ST_TOUCHES ST_TRANSFORM ST_UNION ST_VALIDATE ST_WITHIN ST_X ST_Y STARTPOINT
        STATEMENT_DIGEST STATEMENT_DIGEST_TEXT STR_TO_DATE STRCMP SUBSTR_ORACLE SUBSTRING_INDEX SUBTIME SYS_GUID TAN
        TIME_FORMAT TIME_TO_SEC TIMEDIFF TO_BASE64 TO_CHAR TO_DAYS TO_SECONDS TOUCHES UCASE UNCOMPRESS
        UNCOMPRESSED_LENGTH UNHEX UNIX_TIMESTAMP UPDATEXML UPPER UUID UUID_SHORT UUID_TO_BIN VALIDATE_PASSWORD_STRENGTH
        VERSION WAIT_FOR_EXECUTED_GTID_SET WEEK WEEKDAY WEEKOFYEAR WITHIN WSREP_LAST_SEEN_GTID WSREP_LAST_WRITTEN_GTID
        WSREP_SYNC_WAIT_UPTO_GTID X Y YEARWEEK
        """.split(whereSeparator: \.isWhitespace).map(String.init))
}

use std::collections::{BTreeSet, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::RangeInclusive;

use crate::sql_syntax::SqlGrammar;
use crate::sql_syntax::script::mysql_empty_exponent::{self, Part};
use crate::sql_syntax::script::unicode_spaces;
use crate::unicode_blank::is_blank;

/// How the lexer reads the text whose meaning hangs on who reads it. On
/// MySQL, an executable comment (`/*! … */`, `/*!50100 … */`, MariaDB's
/// `/*M!100100 … */`), a `$tag$` quote, a `DELIMITER` line and a `-- `
/// after the `e` of a number with a point. On SQL Server, the constants
/// nobody measured. On DuckDB, a non-ASCII space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ServerReading {
    /// As the mysql client reads a script to split it: every executable
    /// comment is code, `$` is a name character, and a `DELIMITER` line
    /// is the client's.
    Client,
    /// What one server session runs of the text it is sent: the comments
    /// its version allows, names quoted as its sql_mode says, no
    /// `DELIMITER` line, which only a client reads, and an exponent with
    /// no digits read the way its lexer may read one.
    Server {
        server: Server,
        version: u32,
        quotes: NameQuotes,
        exponents: EmptyExponents,
    },
    TSql(TSqlConstants),
    // Older ClickHouse releases take any text up to the next `$` as a heredoc's tag, current ones only a word's
    // characters, so there `$--$` is a `$` and a comment. The client reads the older rule.
    HeredocWordTags,
    /// As the client reads it, but with no DuckDB pass over its non-ASCII
    /// spaces: each stays a name character, as DuckDB reads one the pass
    /// keeps. The pass is mirrored from one DuckDB version, so a gate also
    /// reads the text without it.
    UnicodeSpacesInNames,
}

// Where a SQL Server constant ends in the cases nobody measured, each read both ways: the `--` of `1E--1` as the
// exponent's sign and a minus rather than a comment, `$1EXEC` as money and an EXEC, and `0x1\` plus a line break plus
// `ATRUNCATE` as `0x1A` and a TRUNCATE, as the T-SQL reference says a backslash goes on with a binary constant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) struct TSqlConstants {
    pub signed_empty_exponents: bool,
    pub money_without_exponents: bool,
    pub continued_binaries: bool,
}

impl ServerReading {
    pub(crate) fn reads_directives(self) -> bool {
        !matches!(self, Self::Server { .. })
    }

    pub(crate) fn blanks_unicode_spaces(self) -> bool {
        self != Self::UnicodeSpacesInNames
    }

    pub(crate) fn heredoc_word_tags(self) -> bool {
        self == Self::HeredocWordTags
    }

    pub(crate) fn tsql(self) -> TSqlConstants {
        match self {
            Self::TSql(constants) => constants,
            _ => TSqlConstants::default(),
        }
    }

    pub(crate) fn empty_exponents(self) -> EmptyExponents {
        match self {
            Self::Server { exponents, .. } => exponents,
            Self::Client | Self::TSql(_) | Self::HeredocWordTags | Self::UnicodeSpacesInNames => {
                EmptyExponents::Unsigned
            }
        }
    }

    pub(crate) fn quotes_dollar_tags(self) -> bool {
        matches!(
            self,
            Self::Server {
                server: Server::MySql81 | Server::MySql81Galera,
                ..
            }
        )
    }

    pub(crate) fn name_quotes(self) -> NameQuotes {
        match self {
            Self::Client | Self::TSql(_) | Self::HeredocWordTags | Self::UnicodeSpacesInNames => NameQuotes::Default,
            Self::Server { quotes, .. } => quotes,
        }
    }
}

// What a MySQL or MariaDB server makes of `1.e-` (`mysql_empty_exponent`): the client reads the `-- ` of `1.e-- 1`
// as a comment, both servers take its first dash as the sign, and MariaDB, unlike MySQL, opens no comment at the
// character after the sign either, so neither dash of `1.e+-- 1` does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum EmptyExponents {
    Unsigned,
    Signed,
    SignedBeforeOneCharacter,
}

/// What a session's sql_mode makes of `"` and `[`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum NameQuotes {
    /// `"` quotes a string and `[` is punctuation.
    Default,
    /// ANSI_QUOTES: `"` quotes a name, where a backslash escapes nothing.
    Ansi,
    /// MariaDB's MSSQL mode: ANSI_QUOTES, and `[name]` quotes a name.
    Brackets,
}

/// The servers that read the same text differently.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Server {
    /// Up to 8.0: five version digits, and `$` is a name character.
    MySql80,
    /// 8.1 and later: six version digits when whitespace follows them,
    /// and `$tag$` opens a quote.
    MySql81,
    MariaDb,
    /// A Galera node also runs `/*!99997` comments.
    MariaDbGalera,
    /// So does a Galera node built on MySQL, such as Percona XtraDB
    /// Cluster, which otherwise reads as the MySQL it is built on.
    MySql80Galera,
    MySql81Galera,
    /// Runs every `/*! */` whatever version it names, and `/*T! */`. It
    /// skips a `/*T![feature] */` that names a feature it lacks.
    TiDb(LackedFeatures),
    /// Reads a statement that fails again with every `/*! */` a plain
    /// comment (`ob_parser.cpp`, not measured).
    OceanBase,
}

/// The features a TiDB server lacks of those a text names, each by its
/// hash.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(crate) struct LackedFeatures([Option<u64>; MAX_FEATURES]);

impl LackedFeatures {
    // One set for each mix of `features` a server can lack, the empty one first. `None` when that is too many.
    fn every_mix(features: &BTreeSet<&[u8]>) -> Option<Vec<LackedFeatures>> {
        if features.len() > MAX_FEATURES {
            return None;
        }
        let mut mixes = vec![Self::default()];
        for (slot, feature) in features.iter().enumerate() {
            mixes.extend(mixes.clone().into_iter().map(|mut mix| {
                mix.0[slot] = Some(feature_id(feature));
                mix
            }));
        }
        Some(mixes)
    }

    fn holds(&self, feature: &[u8]) -> bool {
        self.0.contains(&Some(feature_id(feature)))
    }
}

fn feature_id(feature: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    feature.hash(&mut hasher);
    hasher.finish()
}

impl Server {
    // Every one but TiDB, which a text's own features make several of.
    const ALL_BUT_TIDB: [Server; 7] = [
        Self::MySql80,
        Self::MySql81,
        Self::MariaDb,
        Self::MariaDbGalera,
        Self::MySql80Galera,
        Self::MySql81Galera,
        Self::OceanBase,
    ];

    fn mariadb(self) -> bool {
        matches!(self, Self::MariaDb | Self::MariaDbGalera)
    }

    fn tidb(self) -> bool {
        matches!(self, Self::TiDb(_))
    }

    fn galera(self) -> bool {
        matches!(self, Self::MariaDbGalera | Self::MySql80Galera | Self::MySql81Galera)
    }
}

/// What one executable comment is under a reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum CommentRead {
    /// Code from `content_start` to the `*/` that ends it.
    Runs { content_start: usize },
    /// Skipped to its first `*/`, past one `/* */` of its own.
    Skipped,
}

/// More versions than this in one text are more readings than worth
/// trying, so the text counts as unreadable.
const MAX_VERSIONS: usize = 16;

/// A text that names more TiDB features counts as unreadable too: n of
/// them are 2^n servers.
const MAX_FEATURES: usize = 6;

/// The bytes all readings of one text may lex between them, about a
/// second's work, since Safe Mode reads a statement before it runs.
const MAX_LEXED_BYTES: usize = 32 * 1024 * 1024;

/// MariaDB skips `/*!` comments for these MySQL versions, whose syntax
/// it may lack.
const MARIADB_SKIPS: RangeInclusive<u32> = 50_700..=99_999;

const GALERA_RUNS: u32 = 99_997;

/// Whether all `readings` of `text`, each with backslash escapes on and
/// off, are worth the time they take.
pub(crate) fn worth_lexing(text: &str, readings: usize) -> bool {
    readings * 2 * text.len() <= MAX_LEXED_BYTES
}

/// `bytes` starts at a `/*`. `None` when the reading takes it for a
/// plain comment.
pub(crate) fn read_at(bytes: &[u8], reading: ServerReading) -> Option<CommentRead> {
    if let [b'T', b'!', after @ ..] = bytes.get(2..)? {
        let ServerReading::Server { server, .. } = reading else {
            return None;
        };
        return tidb_comment(after, server);
    }
    let (mariadb_marker, marker_len) = match bytes.get(2..)? {
        [b'!', ..] => (false, 3),
        [b'M', b'!', ..] => (true, 4),
        _ => return None,
    };
    let after = bytes.get(marker_len..).unwrap_or_default();
    let ServerReading::Server { server, version, .. } = reading else {
        let digits = after.iter().take_while(|b| b.is_ascii_digit()).count();
        return Some(CommentRead::Runs {
            content_start: marker_len + digits,
        });
    };
    // MySQL knows no `/*M!`.
    if server == Server::OceanBase || (mariadb_marker && !server.mariadb()) {
        return None;
    }
    let Some((gate, digits)) = version_gate(after, server) else {
        return Some(CommentRead::Runs {
            content_start: marker_len,
        });
    };
    if server.tidb() {
        return Some(CommentRead::Runs {
            content_start: marker_len + digits,
        });
    }
    let skipped = gate > version || (server.mariadb() && !mariadb_marker && MARIADB_SKIPS.contains(&gate));
    Some(match skipped {
        // Galera runs a skipped 99997 past five digits only, a sixth
        // left as code.
        true if server.galera() && gate == GALERA_RUNS => CommentRead::Runs {
            content_start: marker_len + 5,
        },
        true => CommentRead::Skipped,
        false => CommentRead::Runs {
            content_start: marker_len + digits,
        },
    })
}

// `after` follows a `/*T!`. Digits there are code, unlike after `/*!`.
fn tidb_comment(after: &[u8], server: Server) -> Option<CommentRead> {
    const MARKER_LEN: usize = 4;
    let Server::TiDb(lacked) = server else {
        return None;
    };
    let (features, list_len) = tidb_features(after).unwrap_or_default();
    let known = !features.into_iter().any(|feature| lacked.holds(feature));
    known.then_some(CommentRead::Runs {
        content_start: MARKER_LEN + list_len,
    })
}

// The names in the `[a,b]` that `after` opens with, and the list's length. TiDB takes any other list as code.
fn tidb_features(after: &[u8]) -> Option<(Vec<&[u8]>, usize)> {
    let list = after.strip_prefix(b"[")?;
    let part = |b: &u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$' | b',') || *b >= 0x80;
    let len = list.iter().position(|b| !part(b))?;
    let features: Vec<&[u8]> = list[..len].split(|b| *b == b',').collect();
    let whole = list[len] == b']' && !features.iter().any(|feature| feature.is_empty());
    whole.then_some((features, len + 2))
}

/// The version `after`'s leading digits gate the comment on, and how many
/// digits that takes. With fewer than five the comment always runs and
/// the digits are code.
fn version_gate(after: &[u8], server: Server) -> Option<(u32, usize)> {
    let digit = |at: usize| after.get(at).is_some_and(u8::is_ascii_digit);
    if !(0..5).all(digit) {
        return None;
    }
    let six = digit(5)
        && match server {
            Server::MySql80 | Server::MySql80Galera | Server::TiDb(_) | Server::OceanBase => false,
            Server::MySql81 | Server::MySql81Galera => after
                .get(6)
                .is_some_and(|b| matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)),
            Server::MariaDb | Server::MariaDbGalera => true,
        };
    let len = if six { 6 } else { 5 };
    let version = after[..len]
        .iter()
        .fold(0u32, |value, digit| value * 10 + u32::from(digit - b'0'));
    Some((version, len))
}

/// Where the `$tag$` opener that starts at `at` ends, when one does: a
/// tag of letters, digits, `_` or multibyte characters, maybe empty.
pub(crate) fn dollar_tag_end(bytes: &[u8], at: usize) -> Option<usize> {
    let tag = bytes
        .get(at + 1..)?
        .iter()
        .take_while(|&&b| b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80)
        .count();
    let end = at + tag + 2;
    (bytes.get(end - 1) == Some(&b'$')).then_some(end)
}

/// The client's reading of `text`, then each distinct one the servers it
/// may meet give it: each kind of server at version 0 and at each version
/// the text's comments name, since only those change which comments run,
/// and each way a server may read an exponent with no digits that the text
/// writes before a `-- `. On SQL Server, one more for each mix of the
/// constants nobody measured that the text writes. On DuckDB, one more
/// without its pass when the text holds a space the pass may blank. `None`
/// when there are more than are worth trying, or when the version of a
/// comment runs on into such an exponent.
pub(crate) fn server_readings(text: &str, grammar: SqlGrammar) -> Option<Vec<ServerReading>> {
    let mut readings = vec![ServerReading::Client];
    if grammar.lexes_like() == SqlGrammar::MsSql {
        readings.extend(tsql_readings(text));
    }
    if grammar == SqlGrammar::ClickHouse && text.contains('$') {
        readings.push(ServerReading::HeredocWordTags);
    }
    if grammar == SqlGrammar::DuckDb && unicode_spaces::any(text.as_bytes()) {
        readings.push(ServerReading::UnicodeSpacesInNames);
    }
    if !matches!(grammar, SqlGrammar::MySql | SqlGrammar::StarRocks) {
        return Some(readings);
    }
    let bytes = text.as_bytes();
    // Every marker counts, even one inside a string, since another reading
    // may find it outside one.
    let markers: Vec<usize> = ["/*!", "/*M!", "/*T!"]
        .into_iter()
        .flat_map(|marker| text.match_indices(marker).map(|(at, _)| at))
        .collect();
    let dollars = bytes
        .iter()
        .enumerate()
        .any(|(at, &b)| b == b'$' && dollar_tag_end(bytes, at).is_some());
    let directives = text.lines().any(|line| {
        let line = line.trim_start();
        line.get(..9).is_some_and(|word| word.eq_ignore_ascii_case("delimiter")) || line.starts_with("\\d")
    });
    let mut quotes = vec![NameQuotes::Default];
    // Without a backslash, a `"` name and a `"` string end alike.
    if text.contains('"') && text.contains('\\') {
        quotes.push(NameQuotes::Ansi);
    }
    if text.contains('[') {
        quotes.push(NameQuotes::Brackets);
    }
    let exponents = empty_exponents(bytes, &markers)?;
    if markers.is_empty() && !dollars && !directives && quotes.len() == 1 && exponents.len() == 1 {
        return Some(readings);
    }
    // A marker's reading turns on its opener, six digits and the byte
    // after them, or its TiDB features, so markers alike there read alike.
    let mut features = BTreeSet::new();
    let mut shapes = BTreeSet::new();
    for &at in &markers {
        let named = bytes
            .get(at..)
            .and_then(|marker| tidb_features(marker.strip_prefix(b"/*T!")?));
        let list_len = named.as_ref().map_or(0, |(_, len)| *len);
        features.extend(named.into_iter().flat_map(|(names, _)| names));
        shapes.extend(bytes.get(at..(at + 4 + list_len).max(at + 11).min(bytes.len())));
    }
    let tidb = LackedFeatures::every_mix(&features)?;
    let servers: Vec<Server> = Server::ALL_BUT_TIDB
        .into_iter()
        .chain(tidb.into_iter().map(Server::TiDb))
        .collect();
    let mut versions = BTreeSet::from([0]);
    for shape in shapes.iter().filter(|shape| shape.get(2) != Some(&b'T')) {
        let marker_len = if shape.get(2) == Some(&b'M') { 4 } else { 3 };
        let after = shape.get(marker_len..).unwrap_or_default();
        versions.extend(
            servers
                .iter()
                .filter_map(|&server| version_gate(after, server).map(|(version, _)| version)),
        );
        if versions.len() > MAX_VERSIONS {
            return None;
        }
    }
    // Two readings that read every marker, `$tag$`, name quote and empty
    // exponent alike lex the text alike.
    let mut seen = HashSet::new();
    for server in servers {
        for &version in &versions {
            for &quotes in &quotes {
                if quotes == NameQuotes::Brackets && !server.mariadb() {
                    continue;
                }
                for &exponents in &exponents {
                    let reading = ServerReading::Server {
                        server,
                        version,
                        quotes,
                        exponents,
                    };
                    let decisions: Vec<Option<CommentRead>> =
                        shapes.iter().map(|shape| read_at(shape, reading)).collect();
                    if seen.insert((reading.quotes_dollar_tags() && dollars, quotes, exponents, decisions)) {
                        readings.push(reading);
                        // Each reading is lexed with backslash escapes on and off.
                        if !worth_lexing(text, readings.len()) {
                            return None;
                        }
                    }
                }
            }
        }
    }
    Some(readings)
}

// Every mix of the facts the text can turn on, so no two of them together hide what one alone shows.
fn tsql_readings(text: &str) -> Vec<ServerReading> {
    let signed = text.contains("e--") || text.contains("E--");
    let money = text.contains(|c: char| c == '$' || is_tsql_sign(c));
    let continued = text.contains("\\\n") || text.contains("\\\r\n");
    let mut readings = Vec::new();
    for signed_empty_exponents in [false, true] {
        for money_without_exponents in [false, true] {
            for continued_binaries in [false, true] {
                let constants = TSqlConstants {
                    signed_empty_exponents,
                    money_without_exponents,
                    continued_binaries,
                };
                let relevant = (signed || !signed_empty_exponents)
                    && (money || !money_without_exponents)
                    && (continued || !continued_binaries);
                if relevant && constants != TSqlConstants::default() {
                    readings.push(ServerReading::TSql(constants));
                }
            }
        }
    }
    readings
}

// A character outside ASCII that SQL Server keeps out of every name: no letter, digit, blank or control. It opens a
// money constant as `$` does when it is a currency sign.
pub(crate) fn is_tsql_sign(c: char) -> bool {
    !c.is_ascii() && !c.is_alphanumeric() && !is_blank(c) && !c.is_control()
}

// Every `--` after an exponent counts, even one inside a string, since another reading may find it outside one. No
// reading is a server's when the number before one begins at a marker's version digits, as in `/*!500000b1.5e-- 1`:
// MySQL takes five of them and reads `0b1.5e-`, MariaDB six and reads `b1.5e-`, and the lexer reads from the first.
fn empty_exponents(bytes: &[u8], markers: &[usize]) -> Option<Vec<EmptyExponents>> {
    let versions: HashSet<usize> = markers
        .iter()
        .filter(|&&at| bytes.get(at + 2) != Some(&b'T'))
        .map(|&at| at + if bytes.get(at + 2) == Some(&b'M') { 4 } else { 3 })
        .filter(|&start| version_gate(bytes.get(start..).unwrap_or_default(), Server::MySql80).is_some())
        .collect();
    let mut parts = HashSet::new();
    for (at, _) in bytes.windows(2).enumerate().filter(|(_, pair)| pair == b"--") {
        if mysql_empty_exponent::run_start(bytes, at).is_some_and(|start| versions.contains(&start)) {
            return None;
        }
        parts.extend(mysql_empty_exponent::part(bytes, at));
    }
    let mut ways = vec![EmptyExponents::Unsigned];
    if parts.contains(&Part::Sign) {
        ways.push(EmptyExponents::Signed);
    }
    if parts.contains(&Part::Following) {
        ways.push(EmptyExponents::SignedBeforeOneCharacter);
    }
    Some(ways)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TIDB: Server = Server::TiDb(LackedFeatures([None; MAX_FEATURES]));

    fn read(comment: &str, server: Server, version: u32) -> Option<CommentRead> {
        read_at(
            comment.as_bytes(),
            ServerReading::Server {
                server,
                version,
                quotes: NameQuotes::Default,
                exponents: EmptyExponents::Unsigned,
            },
        )
    }

    #[test]
    fn a_version_comment_runs_on_a_server_at_least_that_new() {
        assert_eq!(
            read("/*!80047 x */", Server::MySql80, 80_046),
            Some(CommentRead::Skipped)
        );
        assert_eq!(
            read("/*!80047 x */", Server::MySql81, 80_411),
            Some(CommentRead::Runs { content_start: 8 })
        );
        assert_eq!(
            read("/*!8004 x */", Server::MySql80, 0),
            Some(CommentRead::Runs { content_start: 3 })
        );
        assert_eq!(
            read("/*! x */", Server::MariaDb, 0),
            Some(CommentRead::Runs { content_start: 3 })
        );
    }

    #[test]
    fn each_server_reads_a_sixth_digit_its_own_way() {
        let comment = "/*!101119 x */";
        assert_eq!(
            read(comment, Server::MySql80, 99_999),
            Some(CommentRead::Runs { content_start: 8 })
        );
        assert_eq!(read(comment, Server::MySql81, 99_999), Some(CommentRead::Skipped));
        assert_eq!(
            read("/*!101119,x */", Server::MySql81, 99_999),
            Some(CommentRead::Runs { content_start: 8 })
        );
        assert_eq!(
            read("/*!101119,x */", Server::MariaDb, 101_118),
            Some(CommentRead::Skipped)
        );
    }

    #[test]
    fn mariadb_skips_mysql_57_comments_and_mysql_knows_no_mariadb_ones() {
        assert_eq!(
            read("/*!50700 x */", Server::MariaDb, 101_119),
            Some(CommentRead::Skipped)
        );
        assert_eq!(
            read("/*M!50700 x */", Server::MariaDb, 101_119),
            Some(CommentRead::Runs { content_start: 9 })
        );
        assert_eq!(read("/*M! x */", Server::MySql81, 90_700), None);
        assert_eq!(read("/* x */", Server::MariaDb, 0), None);
    }

    #[test]
    fn a_galera_node_runs_99997_comments_mariadb_skips() {
        for (comment, galera) in [
            ("/*!99997 x */", Some(CommentRead::Runs { content_start: 8 })),
            ("/*!099997 x */", Some(CommentRead::Runs { content_start: 8 })),
            ("/*!999970 x */", Some(CommentRead::Skipped)),
        ] {
            assert_eq!(read(comment, Server::MariaDbGalera, 101_119), galera, "{comment}");
            assert_eq!(
                read(comment, Server::MariaDb, 101_119),
                Some(CommentRead::Skipped),
                "{comment}"
            );
        }
    }

    #[test]
    fn a_mysql_galera_node_runs_99997_comments_mysql_skips() {
        for (galera, mysql, version) in [
            (Server::MySql80Galera, Server::MySql80, 80_036),
            (Server::MySql81Galera, Server::MySql81, 80_403),
        ] {
            assert_eq!(
                read("/*!99997 x */", galera, version),
                Some(CommentRead::Runs { content_start: 8 })
            );
            assert_eq!(read("/*!99997 x */", mysql, version), Some(CommentRead::Skipped));
            assert_eq!(
                read("/*!50700 x */", galera, version),
                Some(CommentRead::Runs { content_start: 8 })
            );
            assert_eq!(read("/*!90000 x */", galera, version), Some(CommentRead::Skipped));
            assert_eq!(read("/*M!99997 x */", galera, version), None);
        }
    }

    #[test]
    fn a_tidb_comment_is_code_on_tidb_only() {
        for (comment, content_start) in [
            ("/*T! x */", 4),
            ("/*T!50000 x */", 4),
            ("/*T![ttl] x */", 9),
            ("/*T![ttl,auto_rand] x */", 19),
            ("/*T![TTL$1] x */", 11),
            // TiDB takes no blank and no empty name in the list, so the bracket is code.
            ("/*T![ttl, auto_rand] x */", 4),
            ("/*T![ttl,] x */", 4),
            ("/*T![] x */", 4),
            ("/*T![ttl", 4),
        ] {
            assert_eq!(
                read(comment, TIDB, 0),
                Some(CommentRead::Runs { content_start }),
                "{comment}"
            );
            for server in [Server::MySql80, Server::MySql81, Server::MariaDb, Server::OceanBase] {
                assert_eq!(read(comment, server, 0), None, "{comment}");
            }
        }
        assert_eq!(read("/*M! x */", TIDB, 0), None);
        for comment in ["/*!99999 x */", "/*!999991 x */"] {
            assert_eq!(
                read(comment, TIDB, 0),
                Some(CommentRead::Runs { content_start: 8 }),
                "{comment}"
            );
        }
    }

    #[test]
    fn tidb_runs_a_comment_when_it_has_every_feature_the_comment_names() {
        let features = BTreeSet::from([b"auto_rand".as_slice(), b"ttl"]);
        let mixes = LackedFeatures::every_mix(&features).unwrap_or_default();
        let runs: Vec<[bool; 3]> = mixes
            .into_iter()
            .map(|lacked| {
                ["/*T![ttl] x */", "/*T![auto_rand] x */", "/*T![auto_rand,ttl] x */"]
                    .map(|comment| read(comment, Server::TiDb(lacked), 0).is_some())
            })
            .collect();
        assert_eq!(
            runs,
            [
                [true, true, true],
                [true, false, false],
                [false, true, false],
                [false, false, false],
            ]
        );

        let text = "SELECT 1 /*T![ttl] , 2 */ /*T![unknown_feature] , 3 */";
        let readings = server_readings(text, SqlGrammar::MySql).unwrap_or_default();
        let decided: HashSet<[bool; 2]> = readings
            .iter()
            .map(|&reading| [9, 26].map(|at| read_at(&text.as_bytes()[at..], reading).is_some()))
            .collect();
        assert_eq!(decided.len(), 4);
    }

    #[test]
    fn oceanbase_may_take_every_executable_comment_for_a_plain_one() {
        for comment in ["/*! x */", "/*!40101 x */", "/*M! x */", "/*T! x */"] {
            assert_eq!(read(comment, Server::OceanBase, 0), None, "{comment}");
        }
    }

    #[test]
    fn each_distinct_reading_is_tried_once() {
        let text = "/*!40101 a */ /*!101119 b */";
        let readings = server_readings(text, SqlGrammar::MySql).unwrap_or_default();
        let decisions: Vec<Vec<Option<CommentRead>>> = readings
            .iter()
            .map(|&reading| {
                [0, 14]
                    .map(|at| read_at(text.as_bytes().get(at..).unwrap_or_default(), reading))
                    .to_vec()
            })
            .collect();
        let runs = |content_start| Some(CommentRead::Runs { content_start });
        let skipped = Some(CommentRead::Skipped);

        assert_eq!(
            decisions,
            [
                vec![runs(8), runs(9)],
                vec![skipped, skipped],
                vec![skipped, runs(8)],
                vec![runs(8), runs(8)],
                vec![runs(8), skipped],
                vec![runs(8), runs(9)],
                vec![None, None],
            ]
        );
        assert_eq!(
            server_readings("SELECT 1", SqlGrammar::MySql),
            Some(vec![ServerReading::Client])
        );
        // A server reads a DELIMITER line as SQL.
        assert_eq!(
            server_readings("SELECT 1;\n  delimiter //", SqlGrammar::MySql).map(|readings| readings.len()),
            Some(2)
        );
        assert_eq!(
            server_readings("SELECT $$x$$", SqlGrammar::MySql).map(|readings| readings.len()),
            Some(3)
        );
        assert_eq!(
            server_readings("SELECT data->'$.a', $x FROM t", SqlGrammar::MySql),
            Some(vec![ServerReading::Client])
        );
        assert_eq!(
            server_readings("SELECT 1 -- e\nFROM t", SqlGrammar::MsSql),
            Some(vec![ServerReading::Client])
        );
        assert_eq!(
            server_readings("SELECT 1E--1", SqlGrammar::MsSql),
            Some(vec![
                ServerReading::Client,
                ServerReading::TSql(TSqlConstants {
                    signed_empty_exponents: true,
                    ..TSqlConstants::default()
                })
            ])
        );
        assert_eq!(
            server_readings("SELECT 1E--1", SqlGrammar::PostgreSql),
            Some(vec![ServerReading::Client])
        );
        assert_eq!(
            server_readings("SELECT /*! 1 */", SqlGrammar::PostgreSql),
            Some(vec![ServerReading::Client])
        );
        assert_eq!(
            server_readings("SELECT\u{a0}1", SqlGrammar::DuckDb),
            Some(vec![ServerReading::Client, ServerReading::UnicodeSpacesInNames])
        );
        for (text, grammar) in [
            ("SELECT 'caf\u{e9}'", SqlGrammar::DuckDb),
            ("SELECT\u{a0}1", SqlGrammar::PostgreSql),
        ] {
            assert_eq!(
                server_readings(text, grammar),
                Some(vec![ServerReading::Client]),
                "{text:?}"
            );
        }
    }

    #[test]
    fn a_constant_nobody_measured_is_read_each_way() {
        assert_eq!(
            server_readings("SELECT name-- e\nFROM t", SqlGrammar::MySql),
            Some(vec![ServerReading::Client])
        );
        for (text, count) in [("SELECT 1.e-- 1", 3), ("SELECT 1.e+-- 1", 3), ("SELECT 1.e--- 1", 4)] {
            assert_eq!(
                server_readings(text, SqlGrammar::MySql).map(|readings| readings.len()),
                Some(count),
                "{text:?}"
            );
        }
        // No server reads a version whose digits run on into such an exponent the way the lexer does.
        assert_eq!(server_readings("SELECT /*!500000b1.5e-- 1 */", SqlGrammar::MySql), None);
        assert_eq!(
            server_readings("SELECT /*M!1001001.e+-- 1\n*/", SqlGrammar::MySql),
            None
        );
        assert!(server_readings("SELECT /*!5000.5e-- 1\n*/", SqlGrammar::MySql).is_some());
        assert!(server_readings("SELECT /*!50000 1.e-- 1\n*/", SqlGrammar::MySql).is_some());
        assert_eq!(
            server_readings("SELECT $1E--1", SqlGrammar::MsSql).map(|readings| readings.len()),
            Some(4)
        );
        for text in ["SELECT $1EXEC('x')", "SELECT \u{a3}1EXEC('x')"] {
            assert_eq!(
                server_readings(text, SqlGrammar::MsSql),
                Some(vec![
                    ServerReading::Client,
                    ServerReading::TSql(TSqlConstants {
                        money_without_exponents: true,
                        ..TSqlConstants::default()
                    })
                ]),
                "{text:?}"
            );
        }
        for text in ["SELECT 0x1\\\nA", "SELECT 0x1\\\r\nA"] {
            assert_eq!(
                server_readings(text, SqlGrammar::MsSql),
                Some(vec![
                    ServerReading::Client,
                    ServerReading::TSql(TSqlConstants {
                        continued_binaries: true,
                        ..TSqlConstants::default()
                    })
                ]),
                "{text:?}"
            );
        }
        for (text, grammar) in [
            ("SELECT 1EXEC, \u{e9}t\u{e9} FROM t", SqlGrammar::MsSql),
            ("SELECT 0x1\\ A", SqlGrammar::MsSql),
            ("SELECT $1EXEC('x')", SqlGrammar::PostgreSql),
        ] {
            assert_eq!(
                server_readings(text, grammar),
                Some(vec![ServerReading::Client]),
                "{text:?}"
            );
        }
        assert_eq!(
            server_readings("SELECT $--$x$--$", SqlGrammar::ClickHouse),
            Some(vec![ServerReading::Client, ServerReading::HeredocWordTags])
        );
        assert_eq!(
            server_readings("SELECT 1", SqlGrammar::ClickHouse),
            Some(vec![ServerReading::Client])
        );
    }

    #[test]
    fn too_many_readings_are_unreadable() {
        let versions: String = (0..20).map(|n| format!("/*!{} x */", 40_000 + n)).collect();
        let features: String = (0..7).map(|n| format!("/*T![f{n}] x */")).collect();
        let long = format!("/*!40000 x */ /*M!40001 y */ '\"\\[' {}", "x".repeat(2 * 1024 * 1024));

        assert_eq!(server_readings(&versions, SqlGrammar::MySql), None);
        assert_eq!(server_readings(&features, SqlGrammar::MySql), None);
        assert_eq!(server_readings(&long, SqlGrammar::MySql), None);
        assert!(server_readings(&"x".repeat(64 * 1024 * 1024), SqlGrammar::MySql).is_some());
    }
}

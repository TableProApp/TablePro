//! Memcached commands as the editor takes them. Memcached has no SQL: a
//! script is one command per line, and what a command can do comes from
//! its name and options, not from a parse.
//!
//! This lives in the driver rather than in `tablepro_core::sql_syntax`
//! because the shared grammar has no Memcached variant yet. The dialect
//! reports `SqlGrammar::Redis` for the editor's line lexing, which splits
//! on the same quoting; the read-only guard and the history check read
//! from here, so they are right whatever the editor highlights.

use tablepro_core::sql_syntax::StatementAccess;

use crate::protocol::{Command, StorageVerb, is_valid_key};

/// A line the client cannot split into arguments.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CommandSyntaxError {
    UnterminatedQuote,
}

/// Why a parsed command is not one the driver runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CommandError {
    Empty,
    Unknown(String),
    WrongArguments { usage: String },
    InvalidKey(String),
    InvalidNumber(String),
}

/// Whether a command may run in the editor, or why it may not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum EditorUse {
    Allowed,
    Refused(&'static str),
}

/// One command of a script, its arguments or the reason the line could
/// not be split.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LexedCommand {
    pub(crate) values: Result<Vec<Vec<u8>>, CommandSyntaxError>,
}

/// Each non-blank line of `text` as a command. Memcached commands are
/// line-oriented, so a newline ends one.
pub(crate) fn split_commands(text: &str) -> Vec<LexedCommand> {
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| LexedCommand { values: tokenize(line) })
        .collect()
}

/// Splits a line on whitespace. Double quotes take `\n`, `\r`, `\t`,
/// `\xHH`, `\"` and `\\`; single quotes take everything as written.
pub(crate) fn tokenize(text: &str) -> Result<Vec<Vec<u8>>, CommandSyntaxError> {
    let mut words: Vec<Vec<u8>> = Vec::new();
    let mut current: Vec<u8> = Vec::new();
    let mut in_word = false;
    let mut scalars = text.chars().peekable();
    while let Some(c) = scalars.next() {
        match c {
            ' ' | '\t' | '\n' | '\r' => {
                if in_word {
                    words.push(std::mem::take(&mut current));
                    in_word = false;
                }
            }
            '\'' => {
                in_word = true;
                loop {
                    match scalars.next() {
                        Some('\'') => break,
                        Some(c) => push_char(&mut current, c),
                        None => return Err(CommandSyntaxError::UnterminatedQuote),
                    }
                }
            }
            '"' => {
                in_word = true;
                read_double_quoted(&mut scalars, &mut current)?;
            }
            c => {
                in_word = true;
                push_char(&mut current, c);
            }
        }
    }
    if in_word {
        words.push(current);
    }
    Ok(words)
}

fn read_double_quoted(
    scalars: &mut std::iter::Peekable<std::str::Chars<'_>>,
    current: &mut Vec<u8>,
) -> Result<(), CommandSyntaxError> {
    while let Some(c) = scalars.next() {
        match c {
            '"' => return Ok(()),
            '\\' => match scalars.next() {
                Some('n') => current.push(b'\n'),
                Some('r') => current.push(b'\r'),
                Some('t') => current.push(b'\t'),
                Some('x') => {
                    let high = scalars.peek().copied().and_then(|c| c.to_digit(16));
                    let digits = high.and_then(|high| {
                        scalars.next();
                        let low = scalars.peek().copied().and_then(|c| c.to_digit(16))?;
                        scalars.next();
                        Some((high * 16 + low) as u8)
                    });
                    match digits {
                        Some(byte) => current.push(byte),
                        None => current.extend_from_slice(b"\\x"),
                    }
                }
                Some(c) => push_char(current, c),
                None => return Err(CommandSyntaxError::UnterminatedQuote),
            },
            c => push_char(current, c),
        }
    }
    Err(CommandSyntaxError::UnterminatedQuote)
}

fn push_char(out: &mut Vec<u8>, c: char) {
    let mut buffer = [0; 4];
    out.extend_from_slice(c.encode_utf8(&mut buffer).as_bytes());
}

/// What `arguments` may do, read from its name and options. A command
/// the driver does not know counts as a write, so a read-only connection
/// refuses it until it is listed.
pub(crate) fn command_access(arguments: &[Vec<u8>]) -> StatementAccess {
    let Some(name) = arguments.first() else {
        return StatementAccess::Read;
    };
    let name = String::from_utf8_lossy(name).to_ascii_lowercase();
    match name.as_str() {
        "get" | "gets" | "version" => StatementAccess::Read,
        "lru_crawler" if second_is(arguments, "metadump") => StatementAccess::Read,
        "stats" => stats_access(&arguments[1..]),
        "flush_all" => StatementAccess::Destructive,
        _ => StatementAccess::Write,
    }
}

fn stats_access(rest: &[Vec<u8>]) -> StatementAccess {
    let words: Vec<String> = rest
        .iter()
        .map(|word| String::from_utf8_lossy(word).into_owned())
        .collect();
    if Command::stats_changes_server(&words) {
        return StatementAccess::Write;
    }
    StatementAccess::Read
}

fn second_is(arguments: &[Vec<u8>], word: &str) -> bool {
    arguments
        .get(1)
        .is_some_and(|value| value.eq_ignore_ascii_case(word.as_bytes()))
}

/// Whether the editor may run the command, or why not. `watch` turns the
/// link into a stream of log lines the editor cannot read, so it is
/// refused before it is sent.
pub(crate) fn editor_use(arguments: &[Vec<u8>]) -> EditorUse {
    match arguments.first() {
        Some(name) if name.eq_ignore_ascii_case(b"watch") => EditorUse::Refused("watch"),
        _ => EditorUse::Allowed,
    }
}

/// Parse one line's arguments into a command, in the order the text
/// protocol takes them. The stored value is the last argument, as the
/// console shows it.
pub(crate) fn parse(arguments: &[Vec<u8>]) -> Result<Command, CommandError> {
    let Some(first) = arguments.first() else {
        return Err(CommandError::Empty);
    };
    let name = String::from_utf8_lossy(first).to_ascii_lowercase();
    let rest = &arguments[1..];
    let usage = |form: &str| CommandError::WrongArguments { usage: form.to_owned() };
    match name.as_str() {
        "get" | "gets" => {
            if rest.is_empty() {
                return Err(usage(&format!("{name} <key> [<key>...]")));
            }
            Ok(Command::Get {
                keys: keys(rest)?,
                with_cas: name == "gets",
            })
        }
        "gat" | "gats" => {
            if rest.len() < 2 {
                return Err(usage(&format!("{name} <exptime> <key> [<key>...]")));
            }
            Ok(Command::GetAndTouch {
                exptime: integer(&rest[0])?,
                keys: keys(&rest[1..])?,
                with_cas: name == "gats",
            })
        }
        "set" | "add" | "replace" | "append" | "prepend" | "cas" => parse_storage(&name, rest),
        "touch" => {
            if rest.len() != 2 {
                return Err(usage("touch <key> <exptime>"));
            }
            Ok(Command::Touch {
                key: key(&rest[0])?,
                exptime: integer(&rest[1])?,
            })
        }
        "delete" => {
            if rest.len() != 1 {
                return Err(usage("delete <key>"));
            }
            Ok(Command::Delete { key: key(&rest[0])? })
        }
        "incr" | "decr" => {
            if rest.len() != 2 {
                return Err(usage(&format!("{name} <key> <delta>")));
            }
            let key = key(&rest[0])?;
            let delta = unsigned(&rest[1])?;
            Ok(if name == "incr" {
                Command::Incr { key, delta }
            } else {
                Command::Decr { key, delta }
            })
        }
        "flush_all" => {
            if rest.len() > 1 {
                return Err(usage("flush_all [<delay>]"));
            }
            Ok(Command::FlushAll {
                delay: rest.first().map(|word| integer(word)).transpose()?,
            })
        }
        "stats" => {
            let words = rest.iter().map(|word| plain_word(word)).collect::<Result<_, _>>()?;
            Ok(Command::Stats { arguments: words })
        }
        "version" => {
            if !rest.is_empty() {
                return Err(usage("version"));
            }
            Ok(Command::Version)
        }
        "lru_crawler" => {
            if rest.len() != 2 || !rest[0].eq_ignore_ascii_case(b"metadump") {
                return Err(usage("lru_crawler metadump <all|hash|slab ids>"));
            }
            Ok(Command::Metadump {
                selector: plain_word(&rest[1])?,
            })
        }
        _ => Err(CommandError::Unknown(name)),
    }
}

/// A storage command, whose value is the last argument. `cas` carries a
/// unique between the byte count and the value.
fn parse_storage(name: &str, rest: &[Vec<u8>]) -> Result<Command, CommandError> {
    if name == "cas" {
        if rest.len() != 5 {
            return Err(CommandError::WrongArguments {
                usage: "cas <key> <flags> <exptime> <cas unique> <value>".to_owned(),
            });
        }
        return Ok(Command::Cas {
            key: key(&rest[0])?,
            flags: flags(&rest[1])?,
            exptime: integer(&rest[2])?,
            unique: unsigned(&rest[3])?,
            value: rest[4].clone(),
        });
    }
    let Some(verb) = StorageVerb::parse(name) else {
        return Err(CommandError::Unknown(name.to_owned()));
    };
    if rest.len() != 4 {
        return Err(CommandError::WrongArguments {
            usage: format!("{name} <key> <flags> <exptime> <value>"),
        });
    }
    Ok(Command::Store {
        verb,
        key: key(&rest[0])?,
        flags: flags(&rest[1])?,
        exptime: integer(&rest[2])?,
        value: rest[3].clone(),
    })
}

fn key(bytes: &[u8]) -> Result<Vec<u8>, CommandError> {
    if is_valid_key(bytes) {
        Ok(bytes.to_vec())
    } else {
        Err(CommandError::InvalidKey(String::from_utf8_lossy(bytes).into_owned()))
    }
}

fn keys(words: &[Vec<u8>]) -> Result<Vec<Vec<u8>>, CommandError> {
    words.iter().map(|word| key(word)).collect()
}

fn plain_word(bytes: &[u8]) -> Result<String, CommandError> {
    if is_valid_key(bytes) {
        Ok(String::from_utf8_lossy(bytes).into_owned())
    } else {
        Err(CommandError::InvalidKey(String::from_utf8_lossy(bytes).into_owned()))
    }
}

fn integer(bytes: &[u8]) -> Result<i64, CommandError> {
    number(bytes)
}

fn unsigned(bytes: &[u8]) -> Result<u64, CommandError> {
    number(bytes)
}

fn flags(bytes: &[u8]) -> Result<u32, CommandError> {
    number(bytes)
}

fn number<T: std::str::FromStr>(bytes: &[u8]) -> Result<T, CommandError> {
    let text = String::from_utf8_lossy(bytes);
    text.parse().map_err(|_| CommandError::InvalidNumber(text.into_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(line: &str) -> Vec<Vec<u8>> {
        tokenize(line).unwrap()
    }

    #[test]
    fn a_line_splits_on_spaces_and_honours_quotes() {
        assert_eq!(
            args("set k 0 0 hi"),
            [
                b"set".to_vec(),
                b"k".to_vec(),
                b"0".to_vec(),
                b"0".to_vec(),
                b"hi".to_vec()
            ]
        );
        assert_eq!(args(r#"set k 0 0 "a b""#)[4], b"a b");
        assert_eq!(args(r#"set k 0 0 "line\nbreak""#)[4], b"line\nbreak");
        assert_eq!(args(r#"set k 0 0 "\xff\x00""#)[4], b"\xff\x00");
        assert_eq!(
            tokenize(r#"set k 0 0 "open"#),
            Err(CommandSyntaxError::UnterminatedQuote)
        );
    }

    #[test]
    fn a_script_is_one_command_per_line() {
        let commands = split_commands("get a\n\n set k 0 0 v ");
        assert_eq!(commands.len(), 2);
        assert_eq!(commands[0].values.as_ref().unwrap()[0], b"get");
        assert_eq!(commands[1].values.as_ref().unwrap()[0], b"set");
    }

    #[test]
    fn reads_and_writes_are_told_apart() {
        assert_eq!(command_access(&args("get k")), StatementAccess::Read);
        assert_eq!(command_access(&args("gets a b")), StatementAccess::Read);
        assert_eq!(command_access(&args("version")), StatementAccess::Read);
        assert_eq!(command_access(&args("stats items")), StatementAccess::Read);
        assert_eq!(command_access(&args("lru_crawler metadump all")), StatementAccess::Read);
        assert_eq!(command_access(&args("set k 0 0 v")), StatementAccess::Write);
        assert_eq!(command_access(&args("delete k")), StatementAccess::Write);
        assert_eq!(command_access(&args("gat 60 k")), StatementAccess::Write);
        assert_eq!(command_access(&args("stats reset")), StatementAccess::Write);
        assert_eq!(command_access(&args("flush_all")), StatementAccess::Destructive);
        assert_eq!(command_access(&args("nosuch")), StatementAccess::Write);
    }

    #[test]
    fn a_stream_command_is_refused() {
        assert_eq!(editor_use(&args("watch fetchers")), EditorUse::Refused("watch"));
        assert_eq!(editor_use(&args("get k")), EditorUse::Allowed);
    }

    #[test]
    fn parsing_puts_the_value_last() {
        assert_eq!(
            parse(&args("set user:1 5 0 hello")).unwrap(),
            Command::Store {
                verb: StorageVerb::Set,
                key: b"user:1".to_vec(),
                flags: 5,
                exptime: 0,
                value: b"hello".to_vec()
            }
        );
        assert_eq!(
            parse(&args("delete k")).unwrap(),
            Command::Delete { key: b"k".to_vec() }
        );
        assert_eq!(
            parse(&args("incr k 3")).unwrap(),
            Command::Incr {
                key: b"k".to_vec(),
                delta: 3
            }
        );
    }

    #[test]
    fn a_bad_line_names_what_is_wrong() {
        assert_eq!(
            parse(&args("set k 0 v")),
            Err(CommandError::WrongArguments {
                usage: "set <key> <flags> <exptime> <value>".to_owned()
            })
        );
        assert!(matches!(
            parse(&args(r#"set "" 0 0 v"#)),
            Ok(Command::Store { .. }) | Err(CommandError::InvalidKey(_))
        ));
        assert_eq!(
            parse(&args("incr k x")),
            Err(CommandError::InvalidNumber("x".to_owned()))
        );
        assert_eq!(
            parse(&args("nosuch a")),
            Err(CommandError::Unknown("nosuch".to_owned()))
        );
    }
}

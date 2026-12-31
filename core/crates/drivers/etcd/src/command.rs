//! The editor runs etcdctl-style commands, one per line. This splits the
//! text, classifies each command as a read or not, and finds the ones
//! that carry a password so the history can leave them out.

/// A command line read into its tokens, the verb first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Command {
    pub name: String,
    pub tokens: Vec<String>,
}

impl Command {
    fn sub(&self) -> Option<&str> {
        self.tokens.get(1).map(String::as_str)
    }

    fn has_flag(&self, flag: &str) -> bool {
        self.tokens
            .iter()
            .any(|token| token == flag || token.starts_with(&format!("{flag}=")))
    }
}

/// One line as the editor reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Lexed {
    Command(Command),
    /// A quote that never closes, so the line is not one command.
    Invalid,
}

/// What a command does, for the read-only guard and Safe Mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tier {
    Read,
    Write,
    Destructive,
}

/// One command per non-blank, non-comment line.
pub(crate) fn split_commands(script: &str) -> Vec<Lexed> {
    script
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| match tokenize(line) {
            Some(tokens) if !tokens.is_empty() => Lexed::Command(Command {
                name: tokens[0].to_ascii_lowercase(),
                tokens,
            }),
            Some(_) => Lexed::Invalid,
            None => Lexed::Invalid,
        })
        .collect()
}

/// Split one line into tokens. `"..."` takes C escapes, `'...'` is
/// literal, a backslash outside quotes escapes the next byte. `None` when
/// a quote never closes.
fn tokenize(line: &str) -> Option<Vec<String>> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut started = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' => {
                if started {
                    tokens.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            '"' => {
                started = true;
                loop {
                    match chars.next()? {
                        '"' => break,
                        '\\' => match chars.next()? {
                            'n' => current.push('\n'),
                            'r' => current.push('\r'),
                            't' => current.push('\t'),
                            other => current.push(other),
                        },
                        other => current.push(other),
                    }
                }
            }
            '\'' => {
                started = true;
                loop {
                    match chars.next()? {
                        '\'' => break,
                        other => current.push(other),
                    }
                }
            }
            '\\' => {
                started = true;
                current.push(chars.next()?);
            }
            other => {
                started = true;
                current.push(other);
            }
        }
    }
    if started {
        tokens.push(current);
    }
    Some(tokens)
}

pub(crate) fn tier(command: &Command) -> Option<Tier> {
    use Tier::{Destructive, Read, Write};
    Some(match command.name.as_str() {
        "get" => Read,
        "put" => Write,
        "del" | "delete" => {
            if command.has_flag("--prefix") || command.has_flag("--from-key") {
                Destructive
            } else {
                Write
            }
        }
        "txn" => Write,
        "watch" => Read,
        "compaction" | "compact" => Destructive,
        "snapshot" => Read,
        "move-leader" => Write,
        "lease" => match command.sub() {
            Some("timetolive" | "list" | "keep-alive") => Read,
            Some("grant") => Write,
            Some("revoke") => Destructive,
            _ => return None,
        },
        "member" => match command.sub() {
            Some("list") => Read,
            Some("add" | "update" | "promote") => Write,
            Some("remove") => Destructive,
            _ => return None,
        },
        "endpoint" => match command.sub() {
            Some("status" | "health" | "hashkv") => Read,
            _ => return None,
        },
        "alarm" => match command.sub() {
            Some("list") => Read,
            Some("disarm") => Write,
            _ => return None,
        },
        "auth" => match command.sub() {
            Some("status") => Read,
            Some("enable") => Write,
            Some("disable") => Destructive,
            _ => return None,
        },
        "user" => match command.sub() {
            Some("list" | "get") => Read,
            Some("add" | "passwd" | "grant-role" | "revoke-role") => Write,
            Some("delete") => Destructive,
            _ => return None,
        },
        "role" => match command.sub() {
            Some("list" | "get") => Read,
            Some("add" | "grant-permission" | "revoke-permission") => Write,
            Some("delete") => Destructive,
            _ => return None,
        },
        _ => return None,
    })
}

/// A command the driver reads but will not run, because it would turn the
/// request into an open stream the editor cannot drain.
pub(crate) fn is_streaming(command: &Command) -> bool {
    command.name == "watch"
}

pub(crate) fn is_read(command: &Command) -> bool {
    matches!(tier(command), Some(Tier::Read)) && !is_streaming(command)
}

/// The verb as a static string, for the editor-refusal error, whose field
/// holds no borrowed input. An unrecognized verb is named plainly.
pub(crate) fn static_name(command: &Command) -> &'static str {
    match command.name.as_str() {
        "get" => "get",
        "put" => "put",
        "del" => "del",
        "delete" => "delete",
        "txn" => "txn",
        "watch" => "watch",
        "compaction" => "compaction",
        "compact" => "compact",
        "snapshot" => "snapshot",
        "move-leader" => "move-leader",
        "lease" => "lease",
        "member" => "member",
        "endpoint" => "endpoint",
        "alarm" => "alarm",
        "auth" => "auth",
        "user" => "user",
        "role" => "role",
        _ => "this command",
    }
}

/// Whether the command sets a password, so its text stays out of the
/// history.
pub(crate) fn carries_credential(command: &Command) -> bool {
    (command.name == "user" && matches!(command.sub(), Some("add" | "passwd")))
        || command.tokens.iter().any(|token| token.contains("password"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(line: &str) -> Command {
        match tokenize(line).map(|tokens| Command {
            name: tokens[0].to_ascii_lowercase(),
            tokens,
        }) {
            Some(command) => command,
            None => panic!("did not tokenize: {line}"),
        }
    }

    #[test]
    fn a_line_splits_into_tokens_with_quotes_and_escapes() {
        assert_eq!(tokenize("get /a/b").unwrap(), vec!["get", "/a/b"]);
        assert_eq!(
            tokenize(r#"put "a key" "a\nvalue""#).unwrap(),
            vec!["put", "a key", "a\nvalue"]
        );
        assert_eq!(tokenize("get 'raw \\n'").unwrap(), vec!["get", "raw \\n"]);
        assert_eq!(tokenize(r#"get "open"#), None);
    }

    #[test]
    fn blank_and_comment_lines_are_dropped() {
        let lexed = split_commands("get a\n\n# a note\nput b c\n");
        assert_eq!(lexed.len(), 2);
        assert!(matches!(&lexed[0], Lexed::Command(c) if c.name == "get"));
    }

    #[test]
    fn reads_are_the_only_read_tier_and_unknown_is_not_a_read() {
        assert!(is_read(&one("get /a --prefix")));
        assert!(is_read(&one("member list")));
        assert!(!is_read(&one("put a b")));
        assert!(!is_read(&one("del a --prefix")));
        assert!(!is_read(&one("auth disable")));
        // Unknown commands count as writes, so a read-only connection refuses them.
        assert!(!is_read(&one("defrag")));
        // Watch is a read but streams, so it is never run.
        assert!(!is_read(&one("watch /a")));
        assert!(is_streaming(&one("watch /a")));
    }

    #[test]
    fn a_delete_by_prefix_is_destructive_and_one_key_is_a_write() {
        assert_eq!(tier(&one("del a")), Some(Tier::Write));
        assert_eq!(tier(&one("del a --prefix")), Some(Tier::Destructive));
        assert_eq!(tier(&one("user delete bob")), Some(Tier::Destructive));
    }

    #[test]
    fn a_command_that_sets_a_password_is_withheld() {
        assert!(carries_credential(&one("user add bob --new-user-password=hunter2")));
        assert!(carries_credential(&one("user passwd bob")));
        assert!(!carries_credential(&one("get /a")));
    }
}

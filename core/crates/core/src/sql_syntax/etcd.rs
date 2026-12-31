//! etcd's command line as the editor takes it, one command a line, read
//! like `etcdctl` reads it. What a command does, and whether it carries a
//! password, come from its name and subcommand, not from a parse.

use crate::sql_syntax::{HistoryRecording, StatementAccess, WithholdReason};

/// Whether etcd commands may go into the query history. `user add` and
/// `user passwd` take a password, and so does any command whose arguments
/// name one. A line whose quotes do not balance is withheld.
pub fn history_recording(text: &str) -> HistoryRecording {
    let mut recording = HistoryRecording::Record;
    for line in commands(text) {
        let Some(tokens) = tokenize(line) else {
            return HistoryRecording::Withhold(WithholdReason::Untokenizable);
        };
        if carries_credential(&tokens) {
            recording = HistoryRecording::Withhold(WithholdReason::CredentialStatement);
        }
    }
    recording
}

/// The strictest access among the commands of `text`. An unknown command
/// counts as a write, so a read-only connection refuses it.
pub fn script_access(text: &str) -> StatementAccess {
    commands(text)
        .filter_map(tokenize)
        .map(|tokens| access(&tokens))
        .max()
        .unwrap_or(StatementAccess::Read)
}

fn carries_credential(tokens: &[String]) -> bool {
    let name = tokens.first().map(String::as_str).unwrap_or_default();
    let sub = tokens.get(1).map(String::as_str);
    (name == "user" && matches!(sub, Some("add" | "passwd")))
        || tokens
            .iter()
            .any(|token| token.to_ascii_lowercase().contains("password"))
}

fn access(tokens: &[String]) -> StatementAccess {
    use StatementAccess::{Destructive, Read, Write};
    let name = tokens.first().map(String::as_str).unwrap_or_default();
    let sub = tokens.get(1).map(String::as_str);
    let has_prefix = tokens
        .iter()
        .any(|token| matches!(token.as_str(), "--prefix" | "--from-key"));
    match name {
        "get" | "watch" | "snapshot" => Read,
        "put" | "txn" | "move-leader" => Write,
        "del" | "delete" => {
            if has_prefix {
                Destructive
            } else {
                Write
            }
        }
        "compaction" | "compact" => Destructive,
        "lease" => match sub {
            Some("timetolive" | "list" | "keep-alive") => Read,
            Some("grant") => Write,
            Some("revoke") => Destructive,
            _ => Write,
        },
        "member" => match sub {
            Some("list") => Read,
            Some("add" | "update" | "promote") => Write,
            Some("remove") => Destructive,
            _ => Write,
        },
        "endpoint" => match sub {
            Some("status" | "health" | "hashkv") => Read,
            _ => Write,
        },
        "alarm" => match sub {
            Some("list") => Read,
            _ => Write,
        },
        "auth" => match sub {
            Some("status") => Read,
            Some("disable") => Destructive,
            _ => Write,
        },
        "user" | "role" => match sub {
            Some("list" | "get") => Read,
            Some("delete") => Destructive,
            _ => Write,
        },
        _ => Write,
    }
}

/// The command lines of `text`: blank lines and `#` comment lines dropped.
fn commands(text: &str) -> impl Iterator<Item = &str> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
}

/// A command line split into tokens, a backslash escaping the next
/// character inside a quote. `None` when a quote never closes.
fn tokenize(line: &str) -> Option<Vec<String>> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut started = false;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for ch in line.chars() {
        if let Some(open) = quote {
            if escaped {
                current.push(ch);
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            } else {
                current.push(ch);
            }
            continue;
        }
        match ch {
            '\'' | '"' => {
                started = true;
                quote = Some(ch);
            }
            c if c.is_whitespace() => {
                if started {
                    tokens.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            c => {
                started = true;
                current.push(c);
            }
        }
    }
    if quote.is_some() {
        return None;
    }
    if started {
        tokens.push(current);
    }
    Some(tokens)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WITHHELD: HistoryRecording = HistoryRecording::Withhold(WithholdReason::CredentialStatement);

    #[test]
    fn a_command_that_sets_a_password_is_withheld() {
        for text in [
            "user add bob --new-user-password=hunter2",
            "user passwd bob",
            "get /a\nuser add ann",
        ] {
            assert_eq!(history_recording(text), WITHHELD, "{text}");
        }
    }

    #[test]
    fn everyday_commands_are_kept() {
        for text in ["get /a --prefix", "put a b", "member list", "# a note\nget /x"] {
            assert_eq!(history_recording(text), HistoryRecording::Record, "{text}");
        }
    }

    #[test]
    fn an_open_quote_is_not_kept() {
        assert_eq!(
            history_recording(r#"get "open"#),
            HistoryRecording::Withhold(WithholdReason::Untokenizable)
        );
    }

    #[test]
    fn reads_writes_and_removals_are_told_apart() {
        assert_eq!(script_access("get /a --prefix"), StatementAccess::Read);
        assert_eq!(script_access("member list"), StatementAccess::Read);
        assert_eq!(script_access("put a b"), StatementAccess::Write);
        assert_eq!(script_access("del a --prefix"), StatementAccess::Destructive);
        assert_eq!(script_access("auth disable"), StatementAccess::Destructive);
        // An unknown command is a write, so a read-only connection refuses it.
        assert_eq!(script_access("defrag"), StatementAccess::Write);
        assert_eq!(script_access("get /a\nput x y"), StatementAccess::Write);
    }
}

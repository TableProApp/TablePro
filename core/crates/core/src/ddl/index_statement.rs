use std::ops::Range;

use crate::sql_syntax::SqlGrammar;
use crate::sql_syntax::catalog_text::{spelled, tokens};
use crate::sql_syntax::script::ScriptTokenKind;

/// A server's own CREATE INDEX text, read far enough to put the index on
/// another table and to compare it with another table's.
///
/// `IndexInfo` keeps the keys alone. The text also has the method, the
/// operator classes, the INCLUDE columns and the key prefixes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexStatement<'a> {
    sql: &'a str,
    grammar: SqlGrammar,
    tokens: Vec<(ScriptTokenKind, Range<usize>)>,
    /// The token `INDEX`. What stands between it and CREATE is the kind.
    keyword: usize,
    /// The tokens of the table's name, after the first ON.
    table: Range<usize>,
    /// Where the index is stored, which belongs to the server it was
    /// read from.
    placement: Option<Range<usize>>,
    /// The table's name in the statement that disables a SQL Server index.
    disabled: Option<Range<usize>>,
}

impl<'a> IndexStatement<'a> {
    /// `None` for text of any other shape.
    pub fn read(sql: &'a str, grammar: SqlGrammar) -> Option<Self> {
        let tokens = tokens(sql, grammar);
        if tokens
            .iter()
            .any(|(kind, _)| matches!(kind, ScriptTokenKind::Unterminated | ScriptTokenKind::Directive))
        {
            return None;
        }
        let mut statement = Self {
            sql,
            grammar,
            tokens,
            keyword: 0,
            table: 0..0,
            placement: None,
            disabled: None,
        };
        if !statement.is_word(0, "CREATE") {
            return None;
        }
        statement.keyword = (1..statement.tokens.len())
            .take_while(|&at| statement.tokens[at].0 == ScriptTokenKind::Word)
            .find(|&at| statement.is_word(at, "INDEX"))?;
        let mut name = statement.keyword + 1;
        if statement.is_word(name, "IF") && statement.is_word(name + 1, "NOT") {
            name += 3;
        }
        let on = statement.name(name)?.end;
        if !statement.is_word(on, "ON") {
            return None;
        }
        // PostgreSQL prints ONLY for a partitioned table's index, and it
        // goes with the table's name.
        let only = grammar.lexes_like() == SqlGrammar::PostgreSql && statement.is_word(on + 1, "ONLY");
        statement.table = on + 1..statement.name(on + 1 + usize::from(only))?.end;
        let end = statement.end();
        statement.placement = statement.placement_before(end, grammar);
        statement.disabled = (end + 1..statement.tokens.len())
            .find(|&at| statement.is_word(at, "ON"))
            .and_then(|on| statement.name(on + 1));
        Some(statement)
    }

    /// The statement with the index on `qualified`, a table's quoted
    /// name, and stored where that server stores one by default.
    pub fn on_table(&self, qualified: &str) -> String {
        let mut edits = vec![(self.bytes(&self.table), qualified)];
        if let Some(placement) = &self.placement {
            let bytes = self.bytes(placement);
            edits.push((self.tokens[placement.start - 1].1.end..bytes.end, ""));
        }
        if let Some(table) = &self.disabled {
            edits.push((self.bytes(table), qualified));
        }
        let mut sql = self.sql.to_owned();
        for (range, text) in edits.into_iter().rev() {
            sql.replace_range(range, text);
        }
        sql
    }

    /// The index as a MySQL `ALTER TABLE ... ADD` takes it. `None` for a
    /// kind other than UNIQUE: the server makes one FULLTEXT index at a
    /// time (error 1795).
    pub fn add_clause(&self) -> Option<String> {
        let plain = self.keyword == 1 || (self.keyword == 2 && self.is_word(1, "UNIQUE"));
        if !plain {
            return None;
        }
        let head = self.sql.get(self.bytes(&(1..self.table.start - 1)))?;
        let rest = self.sql.get(self.bytes(&(self.table.end..self.end())))?;
        Some(format!("{head} {rest}"))
    }

    /// What the index is apart from its name, its table and where it is
    /// stored. Two indexes with one signature do the same. MySQL's COMMENT
    /// counts only with `comments`.
    pub fn signature(&self, fold: bool, comments: bool) -> Vec<String> {
        // Ascending is the default order, and btree PostgreSQL's method.
        let plain = |at: usize| {
            self.is_word(at, "ASC")
                || (self.is_word(at, "USING") && self.is_word(at + 1, "btree"))
                || (at > 0 && self.is_word(at, "btree") && self.is_word(at - 1, "USING"))
                || (!comments && (self.is_comment(at) || (at > 0 && self.is_comment(at - 1))))
        };
        let kept = |at: &usize| !self.placement.as_ref().is_some_and(|placement| placement.contains(at)) && !plain(*at);
        let mut signature: Vec<String> = (1..self.keyword)
            .chain((self.table.end..self.end()).filter(kept))
            .filter_map(|at| {
                let (kind, range) = &self.tokens[at];
                Some(spelled(*kind, self.sql.get(range.clone())?, self.grammar, fold))
            })
            .collect();
        if self.disabled.is_some() {
            signature.push("disabled".to_owned());
        }
        signature
    }

    /// Whether the token starts a `COMMENT 'text'`.
    fn is_comment(&self, at: usize) -> bool {
        let text = self.tokens.get(at + 1).map(|(kind, _)| *kind);
        self.is_word(at, "COMMENT") && text == Some(ScriptTokenKind::StringLiteral)
    }

    /// The token after the statement's last one.
    fn end(&self) -> usize {
        self.tokens
            .iter()
            .position(|(kind, _)| *kind == ScriptTokenKind::Semicolon)
            .unwrap_or(self.tokens.len())
    }

    /// PostgreSQL's and Oracle's TABLESPACE clause, or SQL Server's ON after the keys,
    /// with the partitioning column a scheme takes.
    fn placement_before(&self, end: usize, grammar: SqlGrammar) -> Option<Range<usize>> {
        let word = match grammar.lexes_like() {
            SqlGrammar::PostgreSql | SqlGrammar::Oracle => "TABLESPACE",
            SqlGrammar::MsSql => "ON",
            _ => return None,
        };
        let mut depth = 0usize;
        for at in self.table.end..end {
            match self.tokens[at].0 {
                ScriptTokenKind::OpenParen => depth += 1,
                ScriptTokenKind::CloseParen => depth = depth.saturating_sub(1),
                _ if depth == 0 && self.is_word(at, word) => {
                    let after = self.name(at + 1)?.end;
                    let scheme = after < end && self.tokens[after].0 == ScriptTokenKind::OpenParen;
                    let close = (after..end).find(|&at| self.tokens[at].0 == ScriptTokenKind::CloseParen);
                    return Some(at..close.filter(|_| scheme).map_or(after, |close| close + 1));
                }
                _ => {}
            }
        }
        None
    }

    /// The tokens of the name that starts at `at`, its qualifiers included.
    fn name(&self, at: usize) -> Option<Range<usize>> {
        let is_name = |at: usize| {
            self.tokens
                .get(at)
                .is_some_and(|(kind, _)| matches!(kind, ScriptTokenKind::Word | ScriptTokenKind::QuotedIdentifier))
        };
        let is_dot = |at: usize| {
            self.tokens
                .get(at)
                .is_some_and(|(_, range)| self.sql.get(range.clone()) == Some("."))
        };
        if !is_name(at) {
            return None;
        }
        let mut end = at + 1;
        while is_dot(end) && is_name(end + 1) {
            end += 2;
        }
        Some(at..end)
    }

    fn is_word(&self, at: usize, word: &str) -> bool {
        self.tokens.get(at).is_some_and(|(kind, range)| {
            *kind == ScriptTokenKind::Word
                && self
                    .sql
                    .get(range.clone())
                    .is_some_and(|text| text.eq_ignore_ascii_case(word))
        })
    }

    fn bytes(&self, tokens: &Range<usize>) -> Range<usize> {
        self.tokens[tokens.start].1.start..self.tokens[tokens.end - 1].1.end
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moved(sql: &str, grammar: SqlGrammar, table: &str) -> Option<String> {
        IndexStatement::read(sql, grammar).map(|statement| statement.on_table(table))
    }

    fn same(left: &str, right: &str, grammar: SqlGrammar) -> bool {
        let signature = |sql| {
            IndexStatement::read(sql, grammar)
                .expect("a CREATE INDEX")
                .signature(true, true)
        };
        signature(left) == signature(right)
    }

    #[test]
    fn an_index_moves_to_another_table_with_all_it_says() {
        assert_eq!(
            moved(
                "CREATE INDEX t_k ON staging.t USING gin (k jsonb_path_ops) WITH (fastupdate='off') TABLESPACE fast \
                 WHERE (k IS NOT NULL)",
                SqlGrammar::PostgreSql,
                "\"live\".\"t\""
            )
            .as_deref(),
            Some(
                "CREATE INDEX t_k ON \"live\".\"t\" USING gin (k jsonb_path_ops) WITH (fastupdate='off') WHERE (k IS \
                 NOT NULL)"
            )
        );
        assert_eq!(
            moved(
                "CREATE FULLTEXT INDEX `ft` ON `a`.`t` (`body`) COMMENT 'on t'",
                SqlGrammar::MySql,
                "`b`.`t`"
            )
            .as_deref(),
            Some("CREATE FULLTEXT INDEX `ft` ON `b`.`t` (`body`) COMMENT 'on t'")
        );
        assert_eq!(
            moved(
                "CREATE NONCLUSTERED INDEX [i] ON [a].[t] ([x]) INCLUDE ([y]) ON [ps]([x]);\n\nALTER INDEX [i] ON \
                 [a].[t] DISABLE",
                SqlGrammar::MsSql,
                "[b].[t]"
            )
            .as_deref(),
            Some("CREATE NONCLUSTERED INDEX [i] ON [b].[t] ([x]) INCLUDE ([y]);\n\nALTER INDEX [i] ON [b].[t] DISABLE")
        );
    }

    #[test]
    fn an_oracle_index_moves_without_its_tablespace_and_reads_the_same_bare_or_quoted() {
        let sql = "CREATE UNIQUE INDEX \"S\".\"I\" ON \"S\".\"T\" (\"A\") TABLESPACE \"USERS\"";
        assert_eq!(
            moved(sql, SqlGrammar::Oracle, "\"L\".\"T\"").as_deref(),
            Some("CREATE UNIQUE INDEX \"S\".\"I\" ON \"L\".\"T\" (\"A\")")
        );
        let signature = |sql| {
            IndexStatement::read(sql, SqlGrammar::Oracle)
                .expect("a CREATE INDEX")
                .signature(false, true)
        };
        let bare = signature("CREATE INDEX i ON t (a)");
        assert_eq!(bare, signature("CREATE INDEX \"I\" ON \"T\" (\"A\")"));
        assert_ne!(bare, signature("CREATE INDEX i ON t (\"a\")"));
    }

    #[test]
    fn a_mysql_index_is_added_inside_an_alter_table() {
        let clause = |sql| IndexStatement::read(sql, SqlGrammar::MySql).and_then(|index| index.add_clause());

        assert_eq!(
            clause("CREATE UNIQUE INDEX `on` ON `a`.`t` (`x`(10) DESC) USING BTREE COMMENT 'on t'").as_deref(),
            Some("UNIQUE INDEX `on` (`x`(10) DESC) USING BTREE COMMENT 'on t'")
        );
        assert_eq!(clause("CREATE INDEX i ON t (x)").as_deref(), Some("INDEX i (x)"));
        assert_eq!(clause("CREATE FULLTEXT INDEX `ft` ON `t` (`body`)"), None);
    }

    #[test]
    fn a_comment_counts_only_when_it_is_asked_for() {
        let signature = |sql, comments| {
            IndexStatement::read(sql, SqlGrammar::MySql)
                .expect("a CREATE INDEX")
                .signature(true, comments)
        };
        let plain = "CREATE INDEX i ON `t` (`comment`)";
        let commented = "CREATE INDEX i ON `t` (`comment`) COMMENT 'new'";

        assert_eq!(signature(plain, false), signature(commented, false));
        assert_ne!(signature(plain, true), signature(commented, true));
        assert_ne!(
            signature(plain, false),
            signature("CREATE INDEX i ON `t` (`x`) COMMENT 'new'", false)
        );
    }

    #[test]
    fn text_that_is_no_create_index_is_not_read() {
        for sql in [
            "",
            "CREATE TABLE t (a int)",
            "CREATE INDEX i",
            "DROP INDEX i",
            "CREATE INDEX i ON \"t (a)",
        ] {
            assert_eq!(IndexStatement::read(sql, SqlGrammar::PostgreSql), None, "{sql}");
        }
    }

    #[test]
    fn a_signature_leaves_out_names_and_formatting_and_nothing_else() {
        let pg = SqlGrammar::PostgreSql;
        let plain = "CREATE INDEX a ON s.t USING btree (x)";

        assert!(same(
            plain,
            "create index b on \"other\".\"u\"  using btree (\"x\" ASC)",
            pg
        ));
        assert!(same(plain, "CREATE INDEX a ON s.t USING btree (x) TABLESPACE fast", pg));
        assert!(same(plain, "CREATE INDEX a ON ONLY s.t (x)", pg));
        for different in [
            "CREATE UNIQUE INDEX a ON s.t USING btree (x)",
            "CREATE INDEX a ON s.t USING gin (x)",
            "CREATE INDEX a ON s.t USING btree (x) INCLUDE (y)",
            "CREATE INDEX a ON s.t USING btree (x DESC)",
            "CREATE INDEX a ON s.t USING btree (x) WHERE (x > 0)",
        ] {
            assert!(!same(plain, different, pg), "{different}");
        }
        assert!(!same(
            "CREATE INDEX i ON `t` (`body`(10))",
            "CREATE INDEX i ON `t` (`body`(20))",
            SqlGrammar::MySql
        ));
    }
}

use crate::sql_syntax::script::ScriptTokenKind;

// Where a PL/SQL unit ends, read from the words of one statement as SQL*Plus tells a unit from SQL and then by
// counting what a bare `END` closes. Each rule was run against Oracle 23ai.
#[derive(Debug, Clone, Default)]
pub(crate) struct PlSqlUnit {
    kind: Kind,
    lead: Lead,
    header: Option<Header>,
    open: Vec<Construct>,
    pending: Pending,
    paren_depth: u32,
    // The next word follows a `.` or a `:`, so it is a field or a bind whatever it spells.
    names_next: bool,
    after_dot: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Kind {
    #[default]
    Sql,
    // A block or a stored unit, which the server takes only with its last `;`.
    Unit,
    // A trigger whose body is a CALL, which the server stores invalid when a `;` follows it.
    CallTrigger,
    // The functions and procedures a WITH clause declares, before the query itself.
    InlineRoutines,
    // Java, JavaScript or wrapped text, which only a `/` line ends.
    Opaque,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Lead {
    #[default]
    Start,
    Label,
    Create,
    CreateType,
    Sql,
    With,
    WithRoutine,
    Decided,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Header {
    Subprogram,
    Package,
    Trigger,
    Specification,
    ForeignSource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Construct {
    // Waits for the BEGIN that shares its END.
    Declarations,
    Body,
    CompoundTrigger,
    // A CASE that held a `;` is a statement, and ends at `END CASE`.
    Case { statement: bool },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Pending {
    #[default]
    None,
    End,
    // After a subprogram's IS or AS: its declarations, or a call to code outside PL/SQL.
    Body,
    Language,
    Mle,
    // After an inline routine: another one, or the query.
    Routine,
}

const CREATE_MODIFIERS: [&str; 8] = [
    "OR",
    "REPLACE",
    "EDITIONABLE",
    "NONEDITIONABLE",
    "AND",
    "RESOLVE",
    "COMPILE",
    "NOFORCE",
];

fn is(word: &str, words: &[&str]) -> bool {
    words.iter().any(|known| word.eq_ignore_ascii_case(known))
}

impl PlSqlUnit {
    // Whether the `;` that ends this statement is part of what the server needs.
    pub fn keeps_terminator(&self) -> bool {
        self.kind == Kind::Unit
    }

    pub fn is_opaque(&self) -> bool {
        self.kind == Kind::Opaque
    }

    pub fn observe(&mut self, kind: ScriptTokenKind, text: &str) {
        let after_dot = std::mem::replace(&mut self.after_dot, text == ".");
        let named = std::mem::replace(&mut self.names_next, text == ":" || (text == "." && !after_dot));
        match kind {
            ScriptTokenKind::Word if named || text.starts_with('$') => self.settle(),
            ScriptTokenKind::Word => self.observe_word(text),
            _ => self.observe_other(kind, text),
        }
    }

    pub fn semicolon_ends_statement(&mut self) -> bool {
        self.names_next = false;
        self.after_dot = false;
        match self.kind {
            Kind::Sql | Kind::CallTrigger => return true,
            Kind::Opaque => return false,
            Kind::Unit | Kind::InlineRoutines => {}
        }
        self.settle();
        if self.paren_depth == 0 {
            // A header with no body: a forward declaration, or an entry of a package specification.
            self.header = None;
        }
        if let Some(Construct::Case { statement }) = self.open.last_mut() {
            *statement = true;
        }
        let closed = self.open.is_empty();
        if self.kind == Kind::InlineRoutines {
            if closed {
                self.pending = Pending::Routine;
            }
            return false;
        }
        closed
    }

    fn observe_other(&mut self, kind: ScriptTokenKind, text: &str) {
        match self.lead {
            Lead::Start if text == "<" => self.lead = Lead::Label,
            Lead::Start if text != ">" => self.lead = Lead::Sql,
            Lead::Label if text == ">" => self.lead = Lead::Start,
            Lead::WithRoutine if kind == ScriptTokenKind::QuotedIdentifier => self.start_inline_routine(),
            Lead::With | Lead::WithRoutine => self.lead = Lead::Sql,
            _ => {}
        }
        self.settle();
        match kind {
            ScriptTokenKind::OpenParen => self.paren_depth += 1,
            ScriptTokenKind::CloseParen => self.paren_depth = self.paren_depth.saturating_sub(1),
            _ => {}
        }
    }

    fn observe_word(&mut self, word: &str) {
        match self.lead {
            Lead::Decided => self.observe_unit_word(word),
            Lead::Label => {}
            Lead::Start if is(word, &["DECLARE"]) => self.start_block(Construct::Declarations),
            Lead::Start if is(word, &["BEGIN"]) => self.start_block(Construct::Body),
            Lead::Start if is(word, &["CREATE"]) => self.lead = Lead::Create,
            Lead::Create if is(word, &CREATE_MODIFIERS) => {}
            Lead::Create => self.created(word),
            Lead::CreateType => {
                self.lead = Lead::Decided;
                self.header = Some(match is(word, &["BODY"]) {
                    true => Header::Package,
                    false => Header::Specification,
                });
            }
            // `WITH function AS (...)` names a query.
            Lead::WithRoutine if !is(word, &["AS"]) => self.start_inline_routine(),
            Lead::With if is(word, &["FUNCTION", "PROCEDURE"]) => self.lead = Lead::WithRoutine,
            Lead::Start | Lead::Sql | Lead::With | Lead::WithRoutine => {
                self.lead = match is(word, &["WITH"]) {
                    true => Lead::With,
                    false => Lead::Sql,
                };
            }
        }
    }

    fn start_block(&mut self, construct: Construct) {
        self.lead = Lead::Decided;
        self.kind = Kind::Unit;
        self.open.push(construct);
    }

    fn start_inline_routine(&mut self) {
        self.lead = Lead::Decided;
        self.kind = Kind::InlineRoutines;
        self.header = Some(Header::Subprogram);
        self.paren_depth = 0;
    }

    fn created(&mut self, word: &str) {
        let header = if is(word, &["FUNCTION", "PROCEDURE"]) {
            Header::Subprogram
        } else if is(word, &["PACKAGE"]) {
            Header::Package
        } else if is(word, &["TRIGGER"]) {
            Header::Trigger
        } else if is(word, &["LIBRARY"]) {
            Header::Specification
        } else if is(word, &["TYPE"]) {
            self.lead = Lead::CreateType;
            self.kind = Kind::Unit;
            return;
        } else if is(word, &["JAVA", "MLE"]) {
            self.lead = Lead::Decided;
            self.header = Some(Header::ForeignSource);
            return;
        } else {
            self.lead = Lead::Sql;
            return;
        };
        self.lead = Lead::Decided;
        self.kind = Kind::Unit;
        self.header = Some(header);
    }

    fn observe_unit_word(&mut self, word: &str) {
        match std::mem::take(&mut self.pending) {
            Pending::None => {}
            Pending::End => {
                if self.end_before(word) {
                    return;
                }
            }
            Pending::Body if is(word, &["LANGUAGE"]) => {
                self.pending = Pending::Language;
                return;
            }
            Pending::Body if is(word, &["MLE"]) => {
                self.pending = Pending::Mle;
                return;
            }
            Pending::Body if is(word, &["EXTERNAL"]) => return,
            Pending::Language if is(word, &["JAVA", "C", "JAVASCRIPT"]) => return,
            Pending::Mle if is(word, &["MODULE"]) => return,
            Pending::Mle if is(word, &["LANGUAGE"]) => {
                self.kind = Kind::Opaque;
                return;
            }
            Pending::Body | Pending::Language | Pending::Mle => self.open.push(Construct::Declarations),
            Pending::Routine if is(word, &["FUNCTION", "PROCEDURE"]) => {}
            Pending::Routine => {
                self.kind = Kind::Sql;
                self.lead = Lead::Sql;
                return;
            }
        }
        match self.header {
            Some(header) if self.paren_depth == 0 => self.observe_header_word(header, word),
            Some(_) => {}
            None => self.observe_body_word(word),
        }
    }

    fn observe_header_word(&mut self, header: Header, word: &str) {
        let starts_body = is(word, &["IS", "AS"]);
        match header {
            Header::ForeignSource if starts_body => self.kind = Kind::Opaque,
            Header::ForeignSource => {}
            _ if is(word, &["WRAPPED"]) => self.kind = Kind::Opaque,
            Header::Subprogram if starts_body => {
                self.header = None;
                self.pending = Pending::Body;
            }
            Header::Package if starts_body => self.open_body(Construct::Declarations),
            Header::Specification if starts_body => self.header = None,
            Header::Trigger if is(word, &["DECLARE"]) => self.open_body(Construct::Declarations),
            Header::Trigger if is(word, &["BEGIN"]) => self.open_body(Construct::Body),
            Header::Trigger if is(word, &["COMPOUND"]) => self.open_body(Construct::CompoundTrigger),
            Header::Trigger if is(word, &["CALL"]) => self.kind = Kind::CallTrigger,
            Header::Subprogram | Header::Package | Header::Specification | Header::Trigger => {}
        }
    }

    fn open_body(&mut self, construct: Construct) {
        self.header = None;
        self.open.push(construct);
    }

    fn observe_body_word(&mut self, word: &str) {
        if is(word, &["BEGIN"]) {
            match self.open.last_mut() {
                Some(construct @ Construct::Declarations) => *construct = Construct::Body,
                _ => self.open.push(Construct::Body),
            }
        } else if is(word, &["DECLARE"]) {
            self.open.push(Construct::Declarations);
        } else if is(word, &["CASE"]) {
            self.open.push(Construct::Case { statement: false });
        } else if is(word, &["END"]) {
            self.pending = Pending::End;
        } else if is(word, &["FUNCTION", "PROCEDURE"])
            && self.paren_depth == 0
            && matches!(
                self.open.last(),
                None | Some(Construct::Declarations | Construct::CompoundTrigger)
            )
        {
            self.header = Some(Header::Subprogram);
        }
    }

    // Whether `word` belongs to the END before it.
    fn end_before(&mut self, word: &str) -> bool {
        let ends_expression = self.open.last() == Some(&Construct::Case { statement: false });
        // `FOR i IN 1..CASE ... END LOOP` ends the CASE and opens the loop.
        if !ends_expression && is(word, &["IF", "LOOP"]) {
            return true;
        }
        self.open.pop();
        is(word, &["CASE"])
    }

    fn settle(&mut self) {
        match std::mem::take(&mut self.pending) {
            Pending::None => {}
            Pending::End => {
                self.open.pop();
            }
            Pending::Body | Pending::Language | Pending::Mle => self.open.push(Construct::Declarations),
            Pending::Routine => {
                self.kind = Kind::Sql;
                self.lead = Lead::Sql;
            }
        }
    }
}

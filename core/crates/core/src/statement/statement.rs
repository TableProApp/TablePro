use super::BoundParam;

/// SQL plus the parameters it takes, built together so they cannot
/// drift apart.
///
/// Most engines send every user value as a parameter, so the text holds
/// no value and a cell edit cannot become an injection. An inlining
/// dialect (StarRocks) writes values into the text as escaped literals;
/// `record_sql` then holds the bound form for history.
#[derive(Debug, Clone, PartialEq)]
pub struct Statement {
    sql: String,
    params: Vec<BoundParam>,
    // What to record in history and show on an error in place of `sql`, where the two differ: an inlined save
    // (StarRocks) sends values in the text but records the bound form, so the values never reach history.
    record_sql: Option<String>,
}

impl Statement {
    pub(super) fn new(sql: String, params: Vec<BoundParam>) -> Self {
        Self {
            sql,
            params,
            record_sql: None,
        }
    }

    pub fn sql(&self) -> &str {
        &self.sql
    }

    /// The SQL to record in history and show on an error. Equal to `sql`
    /// unless the statement inlined its values: then this is the bound
    /// form, so a saved cell's value never reaches the history.
    pub fn record_sql(&self) -> &str {
        self.record_sql.as_deref().unwrap_or(&self.sql)
    }

    /// Keep a separate text for recording, built bound while `sql` is
    /// inlined. The two must name the same statement.
    pub fn with_record(mut self, record_sql: String) -> Self {
        self.record_sql = Some(record_sql);
        self
    }

    pub fn params(&self) -> &[BoundParam] {
        &self.params
    }

    pub fn into_parts(self) -> (String, Vec<BoundParam>) {
        (self.sql, self.params)
    }

    /// This statement inside SQL the app wrote around it, such as
    /// `EXPLAIN`. The parameters keep their markers and their order, so
    /// `before` and `after` must not hold a marker of their own: that is
    /// the one way to wrap a statement without letting the two drift
    /// apart, which a public `new` would allow.
    pub fn wrapped(self, before: &str, after: &str) -> Self {
        Self {
            sql: format!("{before}{}{after}", self.sql),
            params: self.params,
            record_sql: self.record_sql.map(|record| format!("{before}{record}{after}")),
        }
    }
}

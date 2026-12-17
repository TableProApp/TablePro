// SQL a client runs from a file in its credential folder, then exits (core ADR 0145). Measured with psql 17, mysql 8.4
// and 9.7, mariadb 11.4, sqlite3 3.54, mongosh 2.14, clickhouse-client 26.11, the Go and ODBC sqlcmd and SQL*Plus 23.26.

use std::fmt;
use std::fmt::Write as _;
use std::path::Path;

use zeroize::Zeroizing;

use super::{
    CliClient, CliEngine, CliField, CliFlavour, CliPlan, CliRefusal, CliTarget, CliTool, CredentialFile, joined, mysql,
    oracle, plain, plan_cli,
};

pub(super) const SQL_FILE: &str = "run.sql";
pub(super) const JS_FILE: &str = "run.js";

// A tab's text, and the database and schema it runs in where the tab names its own.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct CliScript {
    pub sql: String,
    pub database: Option<String>,
    // Only a PostgreSQL or Oracle session has one to move to; SQL Server's is the user's.
    pub schema: Option<String>,
}

impl fmt::Debug for CliScript {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CliScript")
            .field("bytes", &self.sql.len())
            .field("database", &self.database)
            .field("schema", &self.schema)
            .finish()
    }
}

impl CliEngine {
    // redis-cli reads commands only from its standard input, which here is the terminal.
    pub fn runs_files(self) -> bool {
        !matches!(self, Self::Redis)
    }
}

impl CliTarget {
    // Another database of the same server, as a tab moved there opens it.
    fn open_database(&mut self, name: &str) {
        match self.engine {
            CliEngine::Sqlite | CliEngine::Redis | CliEngine::Oracle => {}
            CliEngine::MongoDb => {
                let mongo = &mut self.mongo;
                let unnamed = mongo.auth_database.as_deref().is_none_or(|name| name.trim().is_empty());
                // With no authentication database the plan checks the user in the one it opens, which would move with
                // the tab.
                if unnamed && !mongo.seed_list {
                    let checked_in = Some(self.database.trim()).filter(|name| !name.is_empty());
                    mongo.auth_database = Some(checked_in.unwrap_or("admin").to_owned());
                }
                self.database = name.to_owned();
            }
            _ => self.database = name.to_owned(),
        }
    }
}

pub fn plan_cli_script(
    target: &CliTarget,
    secret: Option<&str>,
    tool: &CliTool,
    roots_file: Option<&Path>,
    credential_dir: &Path,
    script: &CliScript,
) -> Result<CliPlan, CliRefusal> {
    if !target.engine.runs_files() {
        return Err(CliRefusal::FileModeUnsupported {
            client: CliClient::RedisCli,
        });
    }
    let mut target = target.clone();
    if let Some(database) = script.database.as_deref().filter(|name| !name.is_empty()) {
        target.open_database(database);
    }
    let mut plan = plan_cli(&target, secret, tool, roots_file, credential_dir)?;
    let schema = script.schema.as_deref().filter(|name| !name.is_empty());
    let run = Run {
        sql: &script.sql,
        schema,
        credential_dir,
        flavour: tool.flavour,
    };
    match target.engine {
        CliEngine::Postgres => run.psql(&mut plan),
        CliEngine::MySql | CliEngine::MariaDb => run.mysql(&mut plan)?,
        CliEngine::Sqlite => run.sqlite3(&mut plan)?,
        CliEngine::MongoDb => run.mongosh(&mut plan),
        CliEngine::ClickHouse => run.clickhouse_client(&mut plan),
        CliEngine::SqlServer => run.sqlcmd(&mut plan)?,
        CliEngine::Oracle => run.sqlplus(&mut plan)?,
        CliEngine::Redis => {}
    }
    Ok(plan)
}

struct Run<'a> {
    sql: &'a str,
    schema: Option<&'a str>,
    credential_dir: &'a Path,
    flavour: CliFlavour,
}

impl Run<'_> {
    fn file(&self, name: &'static str) -> CredentialFile {
        CredentialFile {
            name,
            contents: Zeroizing::new(self.sql.as_bytes().to_vec()),
        }
    }

    // The path as a word of the client's own command language, which holds none of `breaks`.
    fn path(&self, breaks: &[char]) -> Result<String, CliRefusal> {
        let refused = CliRefusal::ControlCharacter {
            field: CliField::CredentialDir,
        };
        let path = self.credential_dir.join(SQL_FILE).into_os_string();
        let path = path.into_string().map_err(|_| refused.clone())?;
        match path.contains(breaks) {
            true => Err(refused),
            false => Ok(path),
        }
    }

    // A pager would take the result off the screen when it closes.
    fn psql(&self, plan: &mut CliPlan) {
        plan.args.push("--pset=pager=off".into());
        if let Some(schema) = self.schema {
            plan.args.push(joined("--command=SET search_path TO ", quoted(schema)));
        }
        plan.args.push(joined("--file=", self.credential_dir.join(SQL_FILE)));
        plan.env.push(plain("PGCLIENTENCODING", "UTF8"));
        plan.files.push(self.file(SQL_FILE));
    }

    // Either family reads `source` only from a line with no `;` and no `\g`, and takes `/` on Windows too. MySQL's
    // turned its own commands off by default in 9.x; MariaDB's warns about an option it does not know, loose or not.
    fn mysql(&self, plan: &mut CliPlan) -> Result<(), CliRefusal> {
        let path = match cfg!(windows) {
            true => self.path(&[';'])?.replace('\\', "/"),
            false => self.path(&[';', '\\'])?,
        };
        if self.flavour != CliFlavour::MariaDb {
            const COMMANDS: &[u8] = b"[mysql]\nloose-commands\n";
            match plan.files.iter_mut().find(|file| file.name == mysql::OPTION_FILE) {
                Some(file) => file.contents = together(&[&file.contents, COMMANDS]),
                None => {
                    plan.files.push(CredentialFile {
                        name: mysql::OPTION_FILE,
                        contents: Zeroizing::new(COMMANDS.to_vec()),
                    });
                    let options = self.credential_dir.join(mysql::OPTION_FILE);
                    // Where `--no-defaults` stood: both must come first.
                    plan.args[0] = joined("--defaults-file=", options);
                }
            }
        }
        plan.args.push("--default-character-set=utf8mb4".into());
        plan.args.push("--table".into());
        plan.args.push(joined("--execute=source ", path));
        plan.files.push(self.file(SQL_FILE));
        Ok(())
    }

    fn sqlite3(&self, plan: &mut CliPlan) -> Result<(), CliRefusal> {
        let path = self.path(&[])?.replace('\\', "\\\\").replace('"', "\\\"");
        plan.args.push(format!(".read \"{path}\"").into());
        plan.files.push(self.file(SQL_FILE));
        Ok(())
    }

    // `--shell` would leave the prompt open; without it mongosh runs both files and exits. `db` stays what the first
    // one set.
    fn mongosh(&self, plan: &mut CliPlan) {
        plan.args.retain(|argument| argument != "--shell");
        plan.args.push(self.credential_dir.join(JS_FILE).into_os_string());
        plan.files.push(self.file(JS_FILE));
    }

    // With no format it writes bare tab-separated values, where its prompt would draw a table.
    fn clickhouse_client(&self, plan: &mut CliPlan) {
        plan.args.push("--format=PrettyCompact".into());
        plan.args
            .push(joined("--queries-file=", self.credential_dir.join(SQL_FILE)));
        plan.files.push(self.file(SQL_FILE));
    }

    // Both builds read UTF-16 by its mark, where the ODBC one on Windows reads anything else in the account's code page.
    // `-i` takes a list of files split at commas, and the Go build reads it as CSV.
    fn sqlcmd(&self, plan: &mut CliPlan) -> Result<(), CliRefusal> {
        let path = self.path(&[',', '"'])?;
        // Quoted names, as the drivers read them.
        plan.args.push("-I".into());
        plan.args.push("-i".into());
        plan.args.push(path.into());
        let mut contents = Vec::with_capacity(2 + 2 * self.sql.len());
        contents.extend_from_slice(&0xFEFF_u16.to_le_bytes());
        contents.extend(self.sql.encode_utf16().flat_map(u16::to_le_bytes));
        plan.files.push(CredentialFile {
            name: SQL_FILE,
            contents: Zeroizing::new(contents),
        });
        Ok(())
    }

    // A failed login or schema ends it rather than run the file with no connection or in another schema. A blank line inside a statement stays part
    // of it, as in the editor. SQL*Plus runs no statement left open, so the app ends the last one.
    fn sqlplus(&self, plan: &mut CliPlan) -> Result<(), CliRefusal> {
        // The `@` line reads `&` as a variable.
        let path = self.path(&['"', '&'])?;
        let Some(login) = plan.files.iter_mut().find(|file| file.name == oracle::SCRIPT) else {
            return Ok(());
        };
        let mut after = String::new();
        if let Some(schema) = self.schema {
            // Oracle allows no quote in a name.
            if schema.contains(['"', '\r', '\n', '\0']) {
                return Err(CliRefusal::ControlCharacter {
                    field: CliField::Database,
                });
            }
            let _ = writeln!(
                after,
                "SET DEFINE OFF\nALTER SESSION SET CURRENT_SCHEMA = \"{schema}\";\nSET DEFINE ON"
            );
        }
        after.push_str("WHENEVER SQLERROR CONTINUE\nSET SQLBLANKLINES ON\n");
        // A last statement left open takes the next line, and the `.` ends it unrun. With none open both do nothing.
        let _ = writeln!(after, "@\"{path}\"\nSET TERMOUT OFF\n.\nEXIT");
        login.contents = together(&[b"WHENEVER SQLERROR EXIT FAILURE\n", &login.contents, after.as_bytes()]);
        // Unset, it reads the file as ASCII and stores any other letter wrong.
        plan.env.push(plain("NLS_LANG", ".AL32UTF8"));
        plan.files.push(self.file(SQL_FILE));
        Ok(())
    }
}

fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

// Sized up front, so a part holding the password leaves no copy behind.
fn together(parts: &[&[u8]]) -> Zeroizing<Vec<u8>> {
    let mut joined = Zeroizing::new(Vec::with_capacity(parts.iter().map(|part| part.len()).sum()));
    for part in parts {
        joined.extend_from_slice(part);
    }
    joined
}

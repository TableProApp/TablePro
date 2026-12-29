// What the team's library should say, word for word, and the words of it that must never reach the server's database.

use std::collections::BTreeMap;

use secrecy::SecretString;
use serde_json::{Value, json};
use tablepro_records::envelope::SecretKind;
use tablepro_storage::TeamLibraryKind;
use tablepro_sync::api::team_library::{TeamConnection, TeamFolder, TeamItemRef, TeamQuery, TeamSecret, TeamSecrets};
use uuid::Uuid;

use crate::way_in::random_hex;

#[derive(Debug, Clone)]
pub struct Query {
    pub id: Uuid,
    pub name: String,
    pub sql: String,
    pub folder: Option<Uuid>,
}

#[derive(Debug, Clone)]
pub struct Folder {
    pub id: Uuid,
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct Connection {
    pub id: Uuid,
    pub name: String,
    pub host: String,
    pub username: String,
    pub password: Option<String>,
}

// Item by `kind id`, as a reader has it.
pub type Contents = BTreeMap<String, Value>;

#[derive(Debug, Clone)]
pub struct Library {
    pub queries: Vec<Query>,
    pub folders: Vec<Folder>,
    pub connections: Vec<Connection>,
    // What a word of every name, SQL, host and username starts with, those since changed or deleted too.
    pub mark: String,
    // The same of the passwords, which are sealed from the first.
    pub password_mark: String,
}

impl Library {
    // Letters and digits only, so no escaping of the text around it hides it from a search.
    pub fn new() -> Self {
        Self {
            queries: Vec::new(),
            folders: Vec::new(),
            connections: Vec::new(),
            mark: format!("zq{}", random_hex(8)),
            password_mark: format!("zp{}", random_hex(8)),
        }
    }

    fn word(&self) -> String {
        format!("{}{}", self.mark, random_hex(4))
    }

    fn new_name(&self, what: &str) -> String {
        format!("{what} \"{}\" 'đơn hàng' 注文 📦", self.word())
    }

    fn new_sql(&self) -> String {
        format!(
            "select *\n  from orders -- {}\n\twhere note = 'it''s \"mới\" \\ 100%'",
            self.word()
        )
    }

    fn new_password(&self) -> String {
        format!("{}{} pä$$\"\\'", self.password_mark, random_hex(4))
    }

    pub fn add_folder(&mut self, what: &str) -> Uuid {
        let id = Uuid::new_v4();
        let name = self.new_name(what);
        self.folders.push(Folder { id, name });
        id
    }

    pub fn add_query(&mut self, what: &str, folder: Option<Uuid>) -> Uuid {
        let id = Uuid::new_v4();
        let (name, sql) = (self.new_name(what), self.new_sql());
        self.queries.push(Query { id, name, sql, folder });
        id
    }

    pub fn add_connection(&mut self, what: &str, with_password: bool) -> Uuid {
        let id = Uuid::new_v4();
        let name = self.new_name(what);
        let host = format!("{}.internal", self.word());
        let username = self.word();
        let password = with_password.then(|| self.new_password());
        self.connections.push(Connection {
            id,
            name,
            host,
            username,
            password,
        });
        id
    }

    pub fn change_query(&mut self, id: Uuid) -> TeamQuery {
        let sql = self.new_sql();
        let query = self
            .queries
            .iter_mut()
            .find(|query| query.id == id)
            .expect("a query of the library");
        query.sql = sql;
        query.saved()
    }

    // One the team did not keep: a conflict's other side.
    pub fn variant(&self, id: Uuid) -> Query {
        let sql = self.new_sql();
        Query {
            sql,
            ..self.query(id).clone()
        }
    }

    pub fn change_password(&mut self, id: Uuid) -> TeamConnection {
        let password = self.new_password();
        let connection = self
            .connections
            .iter_mut()
            .find(|connection| connection.id == id)
            .expect("a connection of the library");
        connection.password = Some(password);
        connection.saved()
    }

    pub fn remove_query(&mut self, id: Uuid) -> TeamItemRef {
        self.queries.retain(|query| query.id != id);
        TeamItemRef {
            kind: TeamLibraryKind::Query,
            id: id.hyphenated().to_string(),
        }
    }

    pub fn query(&self, id: Uuid) -> &Query {
        self.queries
            .iter()
            .find(|query| query.id == id)
            .expect("a query of the library")
    }

    pub fn connection(&self, id: Uuid) -> &Connection {
        self.connections
            .iter()
            .find(|connection| connection.id == id)
            .expect("a connection of the library")
    }

    pub fn contents(&self) -> Contents {
        let queries = self.queries.iter().map(|query| {
            let folder = query.folder.map(|id| id.hyphenated().to_string());
            let seen = json!({"name": query.name, "sql": query.sql, "folder": folder});
            (key(TeamLibraryKind::Query, &query.id.hyphenated().to_string()), seen)
        });
        let folders = self.folders.iter().map(|folder| {
            let id = folder.id.hyphenated().to_string();
            (key(TeamLibraryKind::Folder, &id), json!({"name": folder.name}))
        });
        let connections = self.connections.iter().map(|connection| {
            let seen = json!({
                "name": connection.name,
                "host": connection.host,
                "username": connection.username,
                "password": connection.password,
            });
            let id = connection.id.hyphenated().to_string();
            (key(TeamLibraryKind::Connection, &id), seen)
        });
        queries.chain(folders).chain(connections).collect()
    }
}

pub fn key(kind: TeamLibraryKind, id: &str) -> String {
    format!("{kind:?} {}", id.to_lowercase())
}

// The members `Library::contents` compares, of an item as a computer holds it.
pub fn seen(kind: TeamLibraryKind, fields: &Value, password: Option<String>) -> Value {
    match kind {
        TeamLibraryKind::Query => {
            let folder = fields["folder_client_id"].as_str().map(str::to_lowercase);
            json!({"name": fields["name"], "sql": fields["query"], "folder": folder})
        }
        TeamLibraryKind::Folder => json!({"name": fields["name"]}),
        TeamLibraryKind::Connection => json!({
            "name": fields["name"],
            "host": fields["host"],
            "username": fields["username"],
            "password": password,
        }),
    }
}

impl Query {
    pub fn saved(&self) -> TeamQuery {
        TeamQuery {
            id: self.id,
            name: self.name.clone(),
            query: self.sql.clone(),
            keyword: None,
            folder: self.folder,
            connection: None,
            sort_order: 0,
        }
    }

    // As an app from before encryption sends it.
    pub fn pushed(&self) -> Value {
        let mut data = json!({"name": self.name, "query": self.sql, "sort_order": 0});
        if let Some(folder) = self.folder {
            data["folder_client_id"] = json!(folder.hyphenated().to_string());
        }
        upsert("query", self.id, &data)
    }
}

impl Folder {
    pub fn saved(&self) -> TeamFolder {
        TeamFolder {
            id: self.id,
            name: self.name.clone(),
            parent: None,
            sort_order: 0,
        }
    }

    pub fn pushed(&self) -> Value {
        upsert("folder", self.id, &json!({"name": self.name, "sort_order": 0}))
    }
}

impl Connection {
    fn settings(&self) -> Value {
        json!({
            "name": self.name,
            "type": "PostgreSQL",
            "host": self.host,
            "port": 5432,
            "database": "shop",
            "username": self.username,
        })
    }

    pub fn saved(&self) -> TeamConnection {
        TeamConnection {
            id: self.id,
            settings: self.settings(),
            secrets: match &self.password {
                Some(password) => TeamSecrets::Set(vec![TeamSecret {
                    kind: SecretKind::Password,
                    value: SecretString::from(password.clone()),
                }]),
                None => TeamSecrets::Keep,
            },
        }
    }

    pub fn pushed(&self) -> Value {
        upsert("connection", self.id, &self.settings())
    }
}

fn upsert(kind: &str, id: Uuid, data: &Value) -> Value {
    json!({"kind": kind, "client_id": id.hyphenated().to_string(), "op": "upsert", "data": data})
}

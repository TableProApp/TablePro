// What the team's library should say, word for word, and the words of it that must never reach the server's database.

use std::collections::BTreeMap;

use secrecy::SecretString;
use serde_json::{Map, Value, json};
use tablepro_records::envelope::SecretKind;
use tablepro_storage::TeamLibraryKind;
use tablepro_sync::api::team_library::{
    TeamConnection, TeamEdit, TeamFolder, TeamItemRef, TeamQuery, TeamSecret, TeamSecrets,
};
use uuid::Uuid;

use crate::way_in::random_hex;

// The members a team never gives a person (0044): the server's copy carries them and no app shows them.
const NEVER_SHOWN: [&str; 1] = ["startupCommands"];

// The most JSON a record of 1 MiB holds once sealed: 191 steps of 4,096 bytes, less the frame an app counts around it.
const LARGEST: usize = 191 * 4_096 - 257;

#[derive(Debug, Clone)]
pub struct Query {
    pub id: Uuid,
    pub name: String,
    pub sql: String,
    pub keyword: Option<String>,
    pub folder: Option<Uuid>,
    pub connection: Option<Uuid>,
    pub sort_order: i64,
    // Members an app newer than this one wrote.
    pub newer: Map<String, Value>,
}

#[derive(Debug, Clone)]
pub struct Folder {
    pub id: Uuid,
    pub name: String,
    pub parent: Option<Uuid>,
    pub sort_order: i64,
}

#[derive(Debug, Clone)]
pub struct Connection {
    pub id: Uuid,
    pub settings: Map<String, Value>,
    pub password: Option<String>,
}

// Item by `kind id`: its whole `fields`, and a connection's password.
pub type Contents = BTreeMap<String, (Value, Option<String>)>;

#[derive(Debug, Clone)]
pub struct Library {
    pub queries: Vec<Query>,
    pub folders: Vec<Folder>,
    pub connections: Vec<Connection>,
    // What a word of every name, SQL, host and username starts with, those since changed or deleted too.
    pub mark: String,
    // The marks of what was written before `new_mark`.
    older_marks: Vec<String>,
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
            older_marks: Vec::new(),
            password_mark: format!("zp{}", random_hex(8)),
        }
    }

    // What is written from now on is told apart from what was.
    pub fn new_mark(&mut self) {
        let mark = format!("zq{}", random_hex(8));
        self.older_marks.push(std::mem::replace(&mut self.mark, mark));
    }

    pub fn marks(&self) -> Vec<String> {
        let mut marks = self.older_marks.clone();
        marks.push(self.mark.clone());
        marks.push(self.password_mark.clone());
        marks
    }

    fn word(&self) -> String {
        format!("{}{}", self.mark, random_hex(4))
    }

    fn new_name(&self, what: &str) -> String {
        format!("{what} \"{}\" 'đơn hàng' 注文 📦", self.word())
    }

    // Every line end, a combining accent beside a composed one, and right-to-left text.
    fn new_sql(&self) -> String {
        format!(
            "select *\r\n  from orders -- {}\n\twhere note = 'it''s \"mới\" \\ 100%'\r-- cafe\u{301} café الطلبات\u{2028}",
            self.word()
        )
    }

    fn new_password(&self) -> String {
        format!("{}{} pä$$\"\\'", self.password_mark, random_hex(4))
    }

    pub fn add_folder(&mut self, what: &str, parent: Option<Uuid>) -> Uuid {
        let id = Uuid::new_v4();
        self.folders.push(Folder {
            id,
            name: self.new_name(what),
            parent,
            sort_order: i64::try_from(self.folders.len()).expect("a small library"),
        });
        id
    }

    pub fn add_query(&mut self, what: &str, folder: Option<Uuid>) -> Uuid {
        let id = Uuid::new_v4();
        self.queries.push(Query {
            id,
            name: self.new_name(what),
            sql: self.new_sql(),
            keyword: None,
            folder,
            connection: None,
            sort_order: i64::try_from(self.queries.len()).expect("a small library"),
            newer: Map::new(),
        });
        id
    }

    // `over` bytes more than the largest that can be sealed.
    pub fn add_largest_query(&mut self, what: &str, over: usize) -> Uuid {
        let id = self.add_query(what, None);
        let query = self.query_mut(id);
        let line = "-- đơn hàng 注文 📦\r\n";
        // A line end takes two bytes more in JSON.
        let line_bytes = line.len() + 2;
        let room = LARGEST + over - query.encoded_len();
        query.sql.push_str(&line.repeat(room / line_bytes));
        query.sql.push_str(&"x".repeat(room % line_bytes));
        assert_eq!(query.encoded_len(), LARGEST + over);
        id
    }

    pub fn add_connection(&mut self, what: &str, with_password: bool) -> Uuid {
        let id = Uuid::new_v4();
        let settings = json!({
            "name": self.new_name(what),
            "type": "PostgreSQL",
            "host": format!("{}.internal", self.word()),
            "port": 5432,
            "database": "shop",
            "username": self.word(),
        });
        self.connections.push(Connection {
            id,
            settings: members(settings),
            password: with_password.then(|| self.new_password()),
        });
        id
    }

    // With everything a shared connection can carry.
    pub fn add_full_connection(&mut self, what: &str) -> Uuid {
        let id = self.add_connection(what, false);
        let more = json!({
            "sshConfig": {
                "enabled": true,
                "host": format!("{}.bastion", self.word()),
                "port": 2222,
                "username": self.word(),
                "authMethod": "Private Key",
                "privateKeyPath": "~/.ssh/id_ed25519",
                "jumpHosts": [{"host": format!("{}.jump", self.word()), "port": 22, "username": "ops"}],
            },
            "sslConfig": {"mode": "Verify CA", "caCertificatePath": "~/certs/ca.pem"},
            "color": "Red",
            "connectTimeoutSeconds": 30,
            "startupCommands": format!("set role app;\r\n-- {} đơn\nset lock_timeout = 5", self.word()),
            "fromANewerApp": {"list": [1, -2.5, true, "注文"], "word": self.word()},
        });
        self.connections
            .last_mut()
            .expect("the connection added")
            .settings
            .extend(members(more));
        id
    }

    // As the editor saves it, over the copy it opened.
    pub fn change_query(&mut self, id: Uuid) -> TeamEdit<TeamQuery> {
        let sql = self.new_sql();
        let query = self.query_mut(id);
        let opened = Some(query.saved());
        query.sql = sql;
        TeamEdit {
            opened,
            edited: query.saved(),
        }
    }

    // One the team did not keep: a conflict's other side.
    pub fn variant(&self, id: Uuid) -> TeamEdit<TeamQuery> {
        let opened = self.query(id).saved();
        TeamEdit {
            edited: TeamQuery {
                query: self.new_sql(),
                ..opened.clone()
            },
            opened: Some(opened),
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

    fn query_mut(&mut self, id: Uuid) -> &mut Query {
        self.queries
            .iter_mut()
            .find(|query| query.id == id)
            .expect("a query of the library")
    }

    pub fn connection(&self, id: Uuid) -> &Connection {
        self.connections
            .iter()
            .find(|connection| connection.id == id)
            .expect("a connection of the library")
    }

    // As the server has it.
    pub fn stored(&self) -> Contents {
        let queries = self
            .queries
            .iter()
            .map(|query| (TeamLibraryKind::Query, query.id, query.fields(), None));
        let folders = self
            .folders
            .iter()
            .map(|folder| (TeamLibraryKind::Folder, folder.id, folder.fields(), None));
        let connections = self.connections.iter().map(|connection| {
            let fields = Value::Object(connection.settings.clone());
            let password = connection.password.clone();
            (TeamLibraryKind::Connection, connection.id, fields, password)
        });
        queries
            .chain(folders)
            .chain(connections)
            .map(|(kind, id, fields, password)| (key(kind, &id.hyphenated().to_string()), (fields, password)))
            .collect()
    }

    // As an app shows it.
    pub fn shown(&self) -> Contents {
        let mut shown = self.stored();
        for (fields, _) in shown.values_mut() {
            let members = fields.as_object_mut().expect("an item's fields");
            members.retain(|name, _| !NEVER_SHOWN.contains(&name.as_str()));
        }
        shown
    }
}

fn members(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(members) => members,
        other => panic!("{other} has no members"),
    }
}

pub fn new<T>(edited: T) -> TeamEdit<T> {
    TeamEdit { opened: None, edited }
}

pub fn key(kind: TeamLibraryKind, id: &str) -> String {
    format!("{kind:?} {}", id.to_lowercase())
}

impl Query {
    pub fn saved(&self) -> TeamQuery {
        TeamQuery {
            id: self.id,
            name: self.name.clone(),
            query: self.sql.clone(),
            keyword: self.keyword.clone(),
            folder: self.folder,
            connection: self.connection,
            sort_order: self.sort_order,
        }
    }

    pub fn fields(&self) -> Value {
        let mut fields = json!({"name": self.name, "query": self.sql, "sort_order": self.sort_order});
        let given = [
            ("keyword", self.keyword.clone()),
            ("folder_client_id", self.folder.map(|id| id.hyphenated().to_string())),
            (
                "connection_client_id",
                self.connection.map(|id| id.hyphenated().to_string()),
            ),
        ];
        for (name, value) in given {
            if let Some(value) = value {
                fields[name] = json!(value);
            }
        }
        for (name, value) in &self.newer {
            fields[name] = value.clone();
        }
        fields
    }

    // As the server measures a record: it writes U+2028 in six bytes and not three.
    fn encoded_len(&self) -> usize {
        self.fields().to_string().len() + 3 * self.sql.matches('\u{2028}').count()
    }

    // As an app from before encryption sends it.
    pub fn pushed(&self) -> Value {
        upsert("query", self.id, &self.fields())
    }
}

impl Folder {
    pub fn saved(&self) -> TeamFolder {
        TeamFolder {
            id: self.id,
            name: self.name.clone(),
            parent: self.parent,
            sort_order: self.sort_order,
        }
    }

    fn fields(&self) -> Value {
        let mut fields = json!({"name": self.name, "sort_order": self.sort_order});
        if let Some(parent) = self.parent {
            fields["parent_client_id"] = json!(parent.hyphenated().to_string());
        }
        fields
    }

    pub fn pushed(&self) -> Value {
        upsert("folder", self.id, &self.fields())
    }
}

impl Connection {
    pub fn saved(&self) -> TeamConnection {
        TeamConnection {
            id: self.id,
            settings: Value::Object(self.settings.clone()),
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
        upsert("connection", self.id, &Value::Object(self.settings.clone()))
    }
}

fn upsert(kind: &str, id: Uuid, data: &Value) -> Value {
    json!({"kind": kind, "client_id": id.hyphenated().to_string(), "op": "upsert", "data": data})
}

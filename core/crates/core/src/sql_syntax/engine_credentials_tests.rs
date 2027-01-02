use super::*;
use crate::sql_syntax::WithholdReason;

const WITHHELD: HistoryRecording = HistoryRecording::Withhold(WithholdReason::CredentialStatement);

// Each driver's statements that carry a secret, with a plain one of the same engine beside them.
const CASES: &[(SqlGrammar, &[&str], &str)] = &[
    (
        SqlGrammar::PostgreSql,
        &[
            "CREATE ROLE r LOGIN PASSWORD 'p'",
            "ALTER USER u WITH PASSWORD $$x$$",
            "CREATE USER MAPPING FOR u SERVER s OPTIONS (password 'b')",
            "CREATE SUBSCRIPTION s CONNECTION 'password=x' PUBLICATION p",
            "SELECT dblink_connect('password=x')",
            "ALTER SYSTEM SET primary_conninfo = 'password=x'",
            "DO $$ BEGIN CREATE ROLE app LOGIN PASSWORD 'p'; END $$",
            "SELECT pgp_sym_encrypt('data', 'passphrase')",
        ],
        "SELECT * FROM users",
    ),
    (
        SqlGrammar::MySql,
        &[
            "CREATE USER 'u'@'%' IDENTIFIED BY 'p'",
            "SET PASSWORD FOR 'u'@'h' = 'x'",
            "CHANGE REPLICATION SOURCE TO SOURCE_PASSWORD='x'",
            "CHANGE MASTER TO MASTER_PASSWORD='x'",
            "GRANT ALL ON *.* TO u IDENTIFIED BY 'p'",
            "START REPLICA USER='u' PASSWORD='p'",
        ],
        "SELECT * FROM users",
    ),
    (
        SqlGrammar::StarRocks,
        &[
            "CREATE USER 'u'@'%' IDENTIFIED BY 'p'",
            "SET PASSWORD FOR 'u'@'%' = 'x'",
            "CREATE EXTERNAL CATALOG hive_cat PROPERTIES(\"aws.s3.secret_key\" = \"s\")",
            "ALTER CATALOG hive_cat SET (\"aws.s3.secret_key\" = \"s\")",
            "CREATE RESOURCE hive PROPERTIES(\"aws.s3.secret_key\" = \"s\")",
            "CREATE REPOSITORY repo WITH BROKER ON LOCATION 's3://b' PROPERTIES(\"aws.s3.secret_key\" = \"s\")",
            "CREATE STORAGE VOLUME v TYPE = S3 PROPERTIES(\"aws.s3.secret_key\" = \"s\")",
            "CREATE ROUTINE LOAD db.job ON t FROM KAFKA(\"property.sasl.password\" = \"p\")",
            "LOAD LABEL db.job (DATA INFILE('s3://b/x') INTO TABLE t) WITH BROKER (\"aws.s3.secret_key\" = \"s\")",
            "EXPORT TABLE t TO 's3://b/out' WITH BROKER (\"aws.s3.secret_key\" = \"s\")",
            "SELECT * FROM FILES(\"path\" = \"s3://b/x\", \"aws.s3.secret_key\" = \"s\")",
            "INSERT INTO FILES(\"path\" = \"s3://b/x\", \"aws.s3.secret_key\" = \"s\") SELECT * FROM t",
            "CREATE EXTERNAL RESOURCE hive PROPERTIES(\"aws.s3.secret_key\" = \"s\")",
            "CREATE EXTERNAL TABLE ext (id INT) ENGINE=hive PROPERTIES(\"aws.s3.secret_key\" = \"s\")",
            "CREATE SECURITY INTEGRATION oidc PROPERTIES(\"client_secret\" = \"s\")",
            "ALTER SECURITY INTEGRATION oidc SET (\"client_secret\" = \"s\")",
            "CREATE GROUP PROVIDER p PROPERTIES(\"bind_password\" = \"s\")",
            "CREATE AI PROVIDER ai PROPERTIES(\"api_key\" = \"s\")",
        ],
        "SELECT * FROM users",
    ),
    (
        SqlGrammar::Sqlite,
        &[
            "PRAGMA key = 'x'",
            "PRAGMA main.rekey = 'x'",
            "ATTACH DATABASE 'other.db' AS other KEY 'x'",
            "ATTACH 'file:other.db?mode=ro&key=x' AS other",
            "ATTACH \"file:other.db?hexkey=00\" AS other",
            "ATTACH 'file:other.db?%74extkey=x' AS other",
        ],
        "ATTACH DATABASE 'other.db' AS other",
    ),
    (
        SqlGrammar::MsSql,
        &[
            "CREATE LOGIN l WITH PASSWORD = N'x'",
            "EXEC sp_password 'o','n'",
            "sp_addlogin 'l','p'",
            "SELECT * FROM OPENROWSET('SQLNCLI','Server=x;PWD=y','q')",
            "BACKUP DATABASE d TO DISK='f' WITH PASSWORD='x'",
            "SELECT ENCRYPTBYPASSPHRASE('passphrase', 'data')",
        ],
        "BACKUP DATABASE d TO DISK='f'",
    ),
    (
        SqlGrammar::ClickHouse,
        &[
            "CREATE USER u IDENTIFIED WITH sha256_password BY 'p'",
            "SELECT * FROM mysql('h','d','t','u','p')",
            "CREATE TABLE t ENGINE = PostgreSQL('h','d','t','u','p')",
            "SELECT * FROM remoteSecure('h', d.t, 'u', 'p')",
            "CREATE NAMED COLLECTION c AS password = 'p'",
        ],
        "SELECT * FROM system.tables",
    ),
    (
        SqlGrammar::DuckDb,
        &[
            "CREATE SECRET s (TYPE s3, KEY_ID 'k', SECRET 'v')",
            "ATTACH 'host=db user=u password=p' AS pg (TYPE postgres)",
            "SET s3_secret_access_key = 'v'",
            "SELECT * FROM postgres_scan('host=db password=p', 'public', 't')",
            "PRAGMA add_parquet_key('k', '0123456789112345')",
        ],
        "SET threads = 4",
    ),
    (
        SqlGrammar::Cql,
        &[
            "CREATE ROLE r WITH PASSWORD = 'secret' AND LOGIN = true",
            "ALTER ROLE r WITH PASSWORD = 'secret'",
            "CREATE ROLE r WITH HASHED PASSWORD = '$2a$10$x'",
            "CREATE USER u WITH PASSWORD 'secret'",
        ],
        "CREATE ROLE r WITH LOGIN = true",
    ),
    (
        SqlGrammar::Oracle,
        &[
            "CREATE USER u IDENTIFIED BY p",
            "CREATE USER u IDENTIFIED BY VALUES 'S:0123'",
            "CREATE USER u IDENTFIED BY p",
            "ALTER USER u IDENTIFIED BY new REPLACE old",
            "GRANT CREATE SESSION TO u IDENTIFIED BY p",
            "CREATE ROLE r IDENTIFIED BY p",
            "ALTER ROLE r IDENTIFIED BY p",
            "SET ROLE r IDENTIFIED BY p",
            "CREATE DATABASE LINK l CONNECT TO u IDENTIFIED BY p USING 'tns'",
            "CREATE SHARED PUBLIC DATABASE LINK l AUTHENTICATED BY u IDENTIFIED BY p",
            "ALTER DATABASE LINK l CONNECT TO u IDENTIFIED BY p",
            "ADMINISTER KEY MANAGEMENT SET KEYSTORE OPEN IDENTIFIED BY p",
            "ADMINISTER KEY MANAGEMENT EXPORT KEYS WITH SECRET \"s\" TO '/tmp/k'",
            "ALTER SYSTEM SET ENCRYPTION KEY IDENTIFIED BY \"p\"",
            "ALTER SYSTEM SET ENCRYPTION WALLET OPEN AUTHENTICATED BY \"p\"",
            "CREATE TABLE t (a NUMBER ENCRYPT USING 'AES256' IDENTIFIED BY p)",
            "CREATE PLUGGABLE DATABASE d ADMIN USER a IDENTIFIED BY p",
            "CREATE PLUGGABLE DATABASE d USING '/d.xml' DECRYPT USING s",
            "BEGIN DBMS_CREDENTIAL.CREATE_CREDENTIAL('c', 'u', 'p'); END;",
            "BEGIN DBMS_CREDENTIAL.UPDATE_CREDENTIAL('c', 'PASSWORD', 'p'); END;",
            "CALL DBMS_SCHEDULER.CREATE_CREDENTIAL('c', 'u', 'p')",
            "BEGIN sys.\"DBMS_CLOUD\".\"CREATE_CREDENTIAL\"('c', 'u', 'p'); END;",
            "BEGIN DBMS_VECTOR.CREATE_CREDENTIAL('c', JSON('{\"private_key\":\"k\"}')); END;",
            "BEGIN UTL_HTTP.SET_WALLET('file:/w', 'p'); END;",
            "BEGIN UTL_HTTP.SET_AUTHENTICATION(r, 'u', 'p'); END;",
            "SELECT UTL_HTTP.REQUEST('https://h', NULL, 'file:/w', 'p') FROM dual",
            "BEGIN UTL_SMTP.AUTH(c, 'u', 'p'); END;",
            "SELECT DBMS_CRYPTO.ENCRYPT(a, 4353, UTL_RAW.CAST_TO_RAW('k')) FROM t",
            "BEGIN DBMS_DATAPUMP.SET_PARAMETER(h, 'ENCRYPTION_PASSWORD', 'p'); END;",
            "BEGIN shop.sign_in(p_user => 'u', p_password => 'p'); END;",
            "DECLARE l_pwd VARCHAR2(30) := 'p'; BEGIN NULL; END;",
            "BEGIN EXECUTE IMMEDIATE 'CREATE USER u IDENTIFIED BY p'; END;",
            "BEGIN EXECUTE IMMEDIATE q'[ALTER USER u IDENTIFIED BY \"p\"]'; END;",
            "BEGIN EXECUTE IMMEDIATE 'GRANT CONNECT TO ' || u || ' IDENTIFIED BY ' || p; END;",
            "DECLARE c INTEGER; BEGIN DBMS_SQL.PARSE(c, 'ALTER USER u IDENTIFIED BY p', 1); END;",
            "CREATE PROCEDURE p IS BEGIN EXECUTE IMMEDIATE 'ALTER USER u IDENTIFIED BY p'; END;",
            "BEGIN run_ddl('ALTER USER u IDENTIFIED BY p'); END;",
            "CALL run_ddl('ALTER USER u IDENTIFIED BY p')",
            "CONNECT u/p@db",
            "SELECT 1 FROM dual;\nBEGIN NULL; END;\n/\nALTER USER u IDENTIFIED BY p",
        ],
        "SELECT password, 'IDENTIFIED BY' FROM users WHERE password = :p CONNECT BY PRIOR id = parent / 2",
    ),
    (SqlGrammar::Redis, &["AUTH s3cret"], "GET k"),
    (
        SqlGrammar::Mongo,
        &["db.createUser({user: 'a', pwd: 'b', roles: []})"],
        "db.users.find()",
    ),
    (
        SqlGrammar::Surreal,
        &["DEFINE USER root ON ROOT PASSWORD 's3cret' ROLES OWNER"],
        "SELECT * FROM person",
    ),
    (
        SqlGrammar::Cypher,
        &["CREATE USER alice SET PASSWORD 'secret'"],
        "MATCH (n:Person) RETURN n",
    ),
    (
        SqlGrammar::Etcd,
        &["user add bob --new-user-password=hunter2"],
        "get /a",
    ),
    (
        SqlGrammar::Elasticsearch,
        &["POST /_security/user/ann\n{\"password\": \"s3cret\"}"],
        "GET /books/_search\n{\"query\": {\"match_all\": {}}}",
    ),
    (
        SqlGrammar::Influx,
        &["CREATE USER \"ada\" WITH PASSWORD 's3cret'"],
        "SELECT * FROM cpu",
    ),
    (
        SqlGrammar::Typesense,
        &["POST /keys\n{\"actions\":[\"*\"]}"],
        "GET /collections",
    ),
];

#[test]
fn every_engine_withholds_its_driver_s_secret_carrying_statements_and_keeps_a_plain_one() {
    for (grammar, secrets, plain) in CASES {
        for sql in *secrets {
            assert_eq!(grammar.history_recording(sql), WITHHELD, "{grammar:?}: {sql}");
        }
        assert_eq!(
            grammar.history_recording(plain),
            HistoryRecording::Record,
            "{grammar:?}: {plain}"
        );
    }
}

#[test]
fn a_file_uri_without_a_key_is_recorded() {
    for sql in [
        "ATTACH 'file:key.db?mode=ro' AS other",
        "ATTACH 'file:other.db#?key=x' AS other",
        "ATTACH 'a?key=x.db' AS other",
    ] {
        assert_eq!(
            SqlGrammar::Sqlite.history_recording(sql),
            HistoryRecording::Record,
            "{sql}"
        );
    }
}

#[test]
fn an_engine_is_named_by_its_driver_id_or_by_the_apple_apps_database_type() {
    for (names, grammar) in [
        (["postgres", "PostgreSQL"].as_slice(), SqlGrammar::PostgreSql),
        (&["mysql", "MySQL", "MariaDB"], SqlGrammar::MySql),
        (&["starrocks", "StarRocks"], SqlGrammar::StarRocks),
        (&["sqlite", "SQLite"], SqlGrammar::Sqlite),
        (&["mssql", "SQL Server"], SqlGrammar::MsSql),
        (&["clickhouse", "ClickHouse"], SqlGrammar::ClickHouse),
        (&["duckdb", "DuckDB"], SqlGrammar::DuckDb),
        (&["cassandra", "Cassandra", "ScyllaDB"], SqlGrammar::Cql),
        (&["oracle", "Oracle"], SqlGrammar::Oracle),
        (&["redis", "Redis"], SqlGrammar::Redis),
        (&["mongodb", "MongoDB"], SqlGrammar::Mongo),
        (&["surrealdb", "SurrealDB"], SqlGrammar::Surreal),
        (&["neo4j", "Neo4j"], SqlGrammar::Cypher),
        (&["etcd"], SqlGrammar::Etcd),
        (&["elasticsearch", "Elasticsearch"], SqlGrammar::Elasticsearch),
        (&["influxdb", "InfluxDB"], SqlGrammar::Influx),
        (&["typesense", "Typesense"], SqlGrammar::Typesense),
    ] {
        for name in names {
            assert_eq!(SqlGrammar::of_engine(name), Some(grammar), "{name}");
        }
    }
    for unknown in ["Redshift", "Snowflake", "", "postgresql"] {
        assert_eq!(SqlGrammar::of_engine(unknown), None, "{unknown}");
    }
}

CREATE TABLE db_connection (id INTEGER NOT NULL, db_type VARCHAR(45) NOT NULL, caption VARCHAR(256) NULL,
  description VARCHAR(200) NULL, options TEXT NULL, settings TEXT NULL, internal_data TEXT NULL, PRIMARY KEY (id));
CREATE TABLE folder_path (id INTEGER NOT NULL, parent_folder_id INTEGER NULL, caption VARCHAR(256) NOT NULL,
  "index" INTEGER NULL, settings TEXT NULL, PRIMARY KEY (id));
CREATE TABLE profile_has_db_connection (profile_id INTEGER NOT NULL, db_connection_id INTEGER NOT NULL,
  folder_path_id INTEGER NOT NULL, "index" INTEGER NULL, PRIMARY KEY (profile_id, db_connection_id));

INSERT INTO folder_path VALUES
  (1, NULL, '/', 0, NULL), (2, 1, 'Imported from MySQL Workbench', 1, NULL), (3, 2, 'Shop', 1, NULL),
  (4, 1, 'Staging', 2, NULL), (5, 2, 'Alpha', 2, NULL), (6, 2, 'Beta', 3, NULL);

INSERT INTO db_connection VALUES
  (1, 'MySQL', 'Orders', '', '{"scheme":"mysql","host":"db.example.com","schema":"orders_2026","ssl-ca":"/certs/ca.pem",
    "user":"app","port":3307,"ssl-mode":"VERIFY_IDENTITY"}', '{}', NULL),
  (2, 'MySQL', 'Warehouse', '', '{"scheme":"mysql","host":"maria.example.com","user":"stock","port":3306,
    "ssl-mode":"REQUIRED","ssl-ca":""}', '{}', NULL),
  (3, 'MySQL', 'Staging', '', '{"scheme":"mysql","host":"staging.example.com","port":3306,"user":"app",
    "password":"never-read","schema":"shop","ssl-mode":"VERIFY_CA","ssl-ca":"/certs/ca.pem"}',
    '{"authenticationHints":{"factors":["caching_sha2_password"],"pluginDir":""}}', NULL),
  (4, 'MySQL', 'Staging tunnel', '', '{"scheme":"mysql","host":"10.0.0.9","port":3306,"user":"app",
    "ssh":"jump@bastion.example.com:2222","ssh-identity-file":"/keys/id","ssh-config-file":"/home/me/.ssh/config"}',
    '{}', NULL),
  (5, 'MySQL', 'Local', '', '{"scheme":"mysql","host":"localhost","socket":"/tmp/mysql.sock","user":"root",
    "ssl-mode":"DISABLED"}', '{}', NULL),
  (6, 'MySQL', 'X', '', '{"scheme":"mysqlx","host":"x.example.com","port":33060,"user":"app"}', '{}', NULL),
  (7, 'MySQL', 'HeatWave', '', '{"scheme":"mysql","host":"10.0.1.2","port":3306,"user":"admin",
    "profile-name":"DEFAULT","bastion-id":"ocid1.bastion.x","mysql-db-system-id":"ocid1.mysqldbsystem.x"}', '{}', NULL),
  (8, 'Sqlite', 'Notes', '', '{"dbFile":"/data/notes.sqlite3","dbName":"main"}', '{}', NULL),
  (9, 'MySQL', 'Broken', '', 'not json', '{}', NULL),
  (10, 'MySQL', 'Deleted', '', '{"host":"gone.example.com"}', '{}', NULL),
  (11, 'MySQL', 'Default socket', '', '{"scheme":"mysql","host":"","user":"root","ssl-mode":"DISABLED"}', '{}', NULL),
  (12, 'MySQL', 'Local socket', '', '{"scheme":"mysql","host":"","socket":"/run/mysqld/mysqld.sock","user":"root",
    "ssl-mode":"DISABLED"}', '{}', NULL),
  (13, 'MySQL', 'LDAP in 26', '', '{"scheme":"mysql","host":"ldap.example.com","port":3306,"user":"alice"}',
    '{"authenticationHints":{"factors":["authentication_ldap_simple"],"pluginDir":""}}', NULL),
  (14, 'MySQL', 'Kerberos in 26', '', '{"scheme":"mysql","host":"krb.example.com","port":3306,"user":"bob"}',
    '{"authenticationHints":{"factors":["password","authentication_kerberos"],"pluginDir":"/tmp/plugins"}}', NULL),
  (15, 'MySQL', 'Main', '', '{"scheme":"mysql","host":"shared.example.com","port":3306,"user":"app",
    "schema":"alpha"}', '{}', NULL),
  (16, 'MySQL', 'Main', '', '{"scheme":"mysql","host":"shared.example.com","port":3306,"user":"app",
    "schema":"beta"}', '{}', NULL),
  (17, 'MySQL', 'Main', '', '{"scheme":"mysql","host":"shared.example.com","port":3306,"user":"app",
    "schema":"gamma"}', '{}', NULL),
  (18, 'MySQL', 'Moved to TCP', '', '{"scheme":"mysql","host":"localhost","port":3306,"user":"root"}', '{}', NULL);

INSERT INTO profile_has_db_connection VALUES
  (1, 1, 3, 1), (1, 2, 2, 1), (1, 3, 4, 1), (1, 4, 4, 2), (1, 5, 1, 1), (1, 6, 1, 2), (1, 7, 1, 3), (1, 8, 1, 4),
  (1, 9, 1, 5), (1, 11, 2, 2), (1, 12, 2, 3), (1, 13, 1, 6), (1, 14, 1, 7),
  (1, 15, 5, 1), (1, 16, 6, 1), (1, 17, 4, 3), (1, 18, 2, 4), (2, 3, 1, 1);

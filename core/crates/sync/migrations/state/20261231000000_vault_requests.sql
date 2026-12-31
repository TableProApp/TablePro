-- Schema 8: the vaults this device asked for and may start the key of.
CREATE TABLE vault_requests (key BLOB PRIMARY KEY NOT NULL, columns BLOB NOT NULL) WITHOUT ROWID;

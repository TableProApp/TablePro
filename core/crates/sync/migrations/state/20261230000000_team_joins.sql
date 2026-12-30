-- Schema 7: who may hold a team key version besides the holders the device could count when it joined there.
CREATE TABLE team_joins (key BLOB PRIMARY KEY NOT NULL, columns BLOB NOT NULL) WITHOUT ROWID;

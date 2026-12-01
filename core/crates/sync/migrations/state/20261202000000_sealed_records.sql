-- Schema 4: per sealed personal record the copy last taken or written, the wire ids, and the mark of the start-over.
CREATE TABLE sealed_floors (key BLOB PRIMARY KEY NOT NULL, columns BLOB NOT NULL) WITHOUT ROWID;
CREATE TABLE sealed_ids (key BLOB PRIMARY KEY NOT NULL, columns BLOB NOT NULL) WITHOUT ROWID;
CREATE TABLE sealed_marks (key BLOB PRIMARY KEY NOT NULL, columns BLOB NOT NULL) WITHOUT ROWID;

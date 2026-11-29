-- Schema 3: the deletions an iCloud zone sent this device, kept for a move that cannot list the zone.
CREATE TABLE zone_deletions (key BLOB PRIMARY KEY NOT NULL, columns BLOB NOT NULL) WITHOUT ROWID;

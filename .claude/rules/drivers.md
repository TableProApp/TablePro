---
paths:
  - "apple/Plugins/MongoDBDriverPlugin/**/*"
  - "apple/Plugins/MQLExportPlugin/**/*"
  - "apple/Plugins/MySQLDriverPlugin/**/*"
  - "apple/Packages/TableProCore/Sources/TableProMySQLCore/**/*"
  - "apple/TableProMobile/**/*MySQL*"
  - "apple/TableProMobile/**/*MariaDB*"
  - "apple/Plugins/RedisDriverPlugin/**/*"
  - "apple/Packages/TableProCore/Sources/TableProRedisCore/**/*"
---

# MongoDB, MySQL and Redis drivers

Each of these prevents writing or reading the wrong data.

## MongoDB

- **Find a document by its row locator**, the exact `_id` the read returned (`PluginQueryResult.rowLocators`), never by the text in the `_id` cell. A string, a number, an ObjectId and a UUID can all look the same. Refuse a row without one.
- **Refuse the whole save when a write can't be expressed exactly** (`PluginRowWriteRefusal`, `MongoDBWriteRefusal`). Don't fall back to a partial filter.
- **Decide UUID decoding once per column** (`BsonDocumentFlattener.columnKinds`). Subtype 4 always decodes. Subtype 3 decodes only when the connection names a representation, because its byte order depends on the driver that wrote it.
- **Write a decoded UUID back as `$binary`**, in statements, queries and MQL export.
- **Binary you didn't decode keeps the type name `BLOB`**, which keeps it out of the inline editor.

## MySQL and MariaDB

- **Set the character set with `MariaDBCharacterSet.establishSession` on every connect.** A server can ignore the one in the handshake. Each result cell decodes by its own field's `charsetnr`.
- **`MySQLCharacterSet` copies the server's tables.** Before you change it, run `apple/scripts/probes/check-mysql-charset-decoding.sh` against a live server.
- **After an automatic reconnect, replay a statement only when `MySQLSessionFootprint.isClean`.** The new session has lost its variables, `USE`, `sql_mode` and any open transaction.

## Redis

- **Cluster routing follows the server's `COMMAND` reply**, merged over the table in `RedisCommandRouting`. Redis 6 sends no routing tips, so the table is what makes `DBSIZE`, `KEYS` and `FLUSHDB` reach every node.
- **Route an unknown command as keyless.** Don't hash its first argument.
- After you edit the table, run `apple/scripts/probes/check-redis-command-routing.sh` against Redis 7 or later.

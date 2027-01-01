# 0168: A connection opens by the driver fields the Mac reads, and never with less TLS than the Mac uses

- **Status**: Accepted; extends 0155
- **Date**: 2027-01-01

## Context

Some of the Mac's drivers decide where a connection goes, whether it is TLS and how it signs in from a field of their own. The core's drivers read the record's `host`, `port`, `ssl_config`, `username` and `network_options`. A connection made on a Mac and synced to Windows or Linux could therefore connect without TLS, to another server or with another login than on the Mac, and TLS chosen on Windows or Linux did not reach the Mac.

[0155](0155-a-libsql-connection-opens-the-mac-s-database-url.md) settled this for libSQL. MongoDB, Kafka, etcd and Elasticsearch have the same problem, and so has an IAM sign-in, for which the Mac raises TLS.

## Decision

1. **One reader, in the store.** `mac_fields` opens a record by the Mac's fields, for a synced record, a team copy, a file and the list on disk. No driver and no app reads them. An app that shows a team copy before it lands asks `team_copy_server`.
2. **The record keeps its own values**, as in 0155. `DeviceOnly::recorded_server` now holds the user name and the network options too. A read changes nothing, so the passwords sealed for the record still open.
3. **An edit is a difference from what was opened**, and goes into the fields the Mac reads. A value the person left alone keeps the record's own, where the record still opens the same with it.
4. **Never less TLS than the Mac uses.**

   | Engine | What decides |
   |---|---|
   | MongoDB | A seed list the Mac looks up and any `*.mongodb.net` host are at least Required, through a tunnel too: Atlas takes no plain connection |
   | Kafka | `kafkaSecurityProtocol`: TLS for SSL and SASL_SSL, at Verify Identity where the record says Disabled; the login only for SASL |
   | etcd | `etcdTlsMode`, and a value this build doesn't know is checked in full. `VerifyCA` is refused (`UnsupportedTlsMode`), since the etcd driver has no such mode |
   | Elasticsearch | An `https://` node is checked in full where the record says Disabled, through a tunnel too, under the node's own name |
   | IAM | At least Required, unless the Cloud SQL proxy carries the connection |

5. **A record without the field keeps its own TLS mode.** The Mac's form always writes the field, so such a record was made elsewhere and connects with that mode today. The first edit here writes the field, a new name included, and the Mac then agrees. Opening the connection or moving it in the list writes nothing.

   Where the field is there it wins, over a stricter mode too, as on the Mac. TLS that an earlier build turned on here without writing the field would be lost that way, but no release could have made such a record: the Kafka and etcd drivers came into the core on 2026-12-31, after `linux-v0.2.0`, and Windows has had no release.
6. **What a person set here wins over a guess.** The Mac takes any `*.mongodb.net` host for a seed list. Here a shard's or a federated database's host, one behind a tunnel, one in a list and one whose record has network options are not. `mongoUseSrv` set to `true` always counts.
7. **A MongoDB list that holds the record's host stays whole and in order, and one without it is ignored.** The Mac keeps the two in step, so an earlier Windows or Linux build moved the host and left the list. Going back to the list would send the new password to the old server.

   Kafka and Elasticsearch go the other way: a list without the host wins over the host, as on the Mac. The Mac dials the list, and a record from before its form had one doesn't repeat it in the host. Through a tunnel the Mac forwards to the list's first server, on the record's port where the entry names none, and so does the core. No released Windows or Linux build had these drivers, so none moved a host and left the list.
8. **A seed list without TLS, which only Linux can make, stays out of `mongoUseSrv`**, since the Mac looks none up in the clear.
9. **A sign-in no driver here has is refused before the connection is dialed**, with an error that names the setting: Kafka with SCRAM and MongoDB with AWS IAM. So is Redis behind Sentinel or in a cluster, whose servers are in the mode's own list. Through a tunnel a cluster opens its list's first node as one server on database 0, as on the Mac, and keys on the other nodes can't be reached. IAM on the SQL engines, Redis and Cassandra, X.509 on MongoDB and a JWT on Trino are refused only where there is no password, since a person can have given one. An edit that turns TLS off for an IAM connection is refused too (`StorageError::IamNeedsTls`), since the next read would raise it again.
10. **The store knows whose names it holds.** etcd is called the same on the Mac and in the core, so `ConnectionStore::naming` says which app the list belongs to, and the Apple apps' lists are left alone.
11. **Preferred opens as the mode the Mac's driver gives it**, where the core's driver has no such mode. One table, `MAC_TLS`, has a row for every engine with TLS, and a test walks the linked drivers, so an engine without a row fails it.

    | Engine | What Preferred opens as |
    |---|---|
    | PostgreSQL, MySQL, StarRocks, KingbaseES, SAP HANA | Preferred, which their drivers have |
    | Oracle | Disabled. The Mac goes without TLS there, and its SSL settings say so. Here the session gives `ConnectionWarning::TlsNotUsed` |
    | libSQL | Verify Identity, as in 0155 |
    | SQL Server | Required |
    | Every other engine | Required, as on the Mac |

    SQL Server is where this differs from the Mac, which starts a new connection on Preferred and encrypts only the sign-in, unless the server insists on more. The queries and results can then be read on the way, and the core's driver has no such mode. Every server since SQL Server 2005 has at least a certificate of its own, and Required doesn't check it, so next to none is lost.

    The record keeps Preferred until a person chooses another mode. The form shows the mode that opens. On Windows and Linux, a SQL Server record that says Preferred can't be set to Required in one step, because the form shows that mode already. Save another mode first, then Required.

## Consequences

- A connection that went out without TLS, or signed in with no TLS, because its field was not read now uses TLS, and can fail on a server whose certificate this device doesn't trust.
- MongoDB with several listed hosts or a replica set name went to one host and now uses discovery. It fails where this device can't resolve the names the members give themselves, as it does on the Mac.
- A connection that signs in with IAM on the Mac can't go without TLS here, with a password of its own either. The form says why.
- A SQL Server that takes no TLS at all opens on the Mac with Preferred and not here. A person can choose Disabled, which the Mac then gets too.
- Kafka and Elasticsearch connect to one server of a list. Another is not tried when it is down, as it is on the Mac.
- An edited MongoDB connection has its seed list, authentication database and replica set both in the Mac's fields and in `network_options`, which released builds read. Where the two differ the Mac's field wins. One cleared on the Mac stays in `network_options` until it is cleared here too.
- A file the Mac's fields name, such as `etcdCaCertPath`, is on the Mac, so each device has its own.

## Alternatives considered

- **Each driver reads the Mac's fields.** The form, the review and the password prompt would show another server than the one dialed.
- **Write the opened values into the record on the first read.** Every device would push, and the passwords would have to be sealed again.
- **Refuse every record whose fields and TLS mode disagree.** Most of them have one clear meaning on the Mac.

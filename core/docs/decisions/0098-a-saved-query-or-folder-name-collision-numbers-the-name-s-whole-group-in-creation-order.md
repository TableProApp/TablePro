# 0098: A saved query or folder name collision numbers the name's whole group in creation order

- **Status**: Accepted; amends 0052
- **Date**: 2026-11-29

## Context

[0052](0052-synced-records-have-canonical-ids.md), Collisions, settles two saved queries of one connection, or two folders under one parent, that a pull or a move brings under one name: the record created first keeps the name, and each other takes the first free `<name> (2)`, `(3)` and on. The store settles each write the engine applies, so a pull settles page by page.

The number depended on what the device held when the collision showed up, as profile numbers did before [0083](0083-a-profile-name-collision-numbers-the-name-s-whole-group-by-id.md). Queries `A`, `B` and `C`, created in that order and all named `Daily`, give `B = Daily (2)` and `C = Daily (3)` on a device that pulls them on one page. A device that pulls `B` and `C` on one page and `A` on the next gives `C = Daily (2)`, then `B = Daily (3)`. Each device pushes its renames, so two devices push different names for one query. A copy numbered on another device collided again: a device holding `C = Daily (2)` that pulled `B = Daily (2)` made `C = Daily (2) (2)`.

## Decision

- **The group.** A saved query named `<name>`, or `<name> (N)` with `N` a number from 2 with no leading zero, is in the group of `<name>` among the queries of its connection, or of none, compared exactly as their name index compares. A folder is in it among the folders of its connection, or of none, under its parent, compared without case. Only the last such suffix counts, so `Daily (2) (3)` is in the group of `Daily (2)`. `Daily (1)` and `Daily (02)` are names of their own.
- **When it settles.** When a write brings a record into a group in which two records hold one name: a pull, a move, or a pulled folder lifted out of a cycle or past the depth cap. A group with no collision keeps its names, whatever numbers they carry.
- **How it settles.** Of the records named `<name>` itself, the one created first in 0052's order keeps the name: the earliest `created_at`, then the lowest id compared as bytes. Every other record in the group, in that order, takes `<name> (2)`, `(3)` and on, with its own spelling of `<name>`. A record whose name is already the one it takes is not written. Each rename is written as this device's edit, as 0052 says.
- Two held records can trade numbers in one write, and SQLite checks a unique index row by row, so an update in place would meet the name the other still holds. The store moves the held rows it changes to a temporary table, writes their new names there, and puts them back under their rowids.
- `tablepro_storage::numbered_names` numbers a group from its records in order and how their place compares names. 0083's profiles number by it too, with the lowest id as the order.
- Keywords settle as 0052 says. Local writes that need a free name keep taking the first one, as a folder lifted out of a deleted connection's folder does: the rename goes up as this device's edit, and a device it collides on numbers the group then.

## Rationale

A device cannot tell a number this rule gave from one a person typed, and a number given on an earlier page or by another device has to count, or the copy collides again. Putting numbered names in their name's group and numbering the group in 0052's order makes the result, once a device holds the whole group of records made under one name with no number, depend only on that group, not on the page or the device that brought each. Saved queries and folders keep their creation time on every device, so the order stays 0052's rather than 0083's lowest id.

## Consequences

- Every device that holds the whole group gives records made under one name with no number the same names, whatever pages brought them. A device that numbered part of the group before the rest reached it can push other names meanwhile, and numbers the group again, the same way, once the rest arrives with a collision.
- A pull never stacks a second number. A folder lifted out of a deleted connection's folder still takes the first free name, `Daily (2) (2)` beside another `Daily (2)`, as a local edit.
- A query or folder a person named `<name> (N)` can take another number when a pull brings a second `<name>`. A saved query is found by its id and its keyword, so only the name a list shows changes.
- A number already in the names changes only when its group collides while this device holds it. Two devices can push different names for a while, and once each holds the whole group they number it the same way, a rename or two later.
- A deletion renumbers nothing: the numbers left keep their gaps until the group collides again.
- When the colliding names carry no number, the record created first still keeps the name, so a device running an earlier build agrees on which record keeps it. Two records of one numbered name, `Daily (3)`, are numbered from 2 under `Daily` here, where an earlier build kept `Daily (3)` for the one created first and gave the other `Daily (3) (2)`.

## Alternatives considered

- **Settle once per pull, after its last page.** The unique name indexes refuse a page that leaves two records under one name, and a record that reaches the server after the pull still gets a number that depends on timing.
- **Keep the numbers a group holds and number only the colliding records.** The page split still gives different numbers: the first page's copy keeps `(2)` and the second page's takes `(3)`.
- **Number the group whenever a pull brings a record into it, with or without a collision.** A person's `Daily` and `Daily (2024)` would become `Daily` and `Daily (2)` on the first pull.
- **Update the renamed rows in place.** Two held rows that trade numbers would each need the name the other still holds, and no order of updates gets both past the unique index.
- **Delete the renamed rows and insert them again from memory.** It would read every renamed query's text, up to 1 MiB each, into the process.

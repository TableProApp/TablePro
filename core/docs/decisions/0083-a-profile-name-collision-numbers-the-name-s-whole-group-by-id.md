# 0083: A profile name collision numbers the name's whole group by id

- **Status**: Accepted; amends 0075 and 0078
- **Date**: 2026-11-29

## Context

[0075](0075-the-downgrade-mirror-record-rules-and-team-library-readings-are-settled.md), Credential profile names, and [0078](0078-ssh-profile-names-settle-by-lowest-id.md) settle two credential or SSH profiles of one name that a pull brings together: the lowest id keeps the name, and each other takes the first free `<name> (2)`, `(3)` and on. 0078's Consequences accept that three or more such profiles can be numbered differently on two devices.

The number depended on what the device held when the collision showed up. Profiles `A < B < C`, all named `Ops`, give `B = Ops (2)` and `C = Ops (3)` on a device that pulls them on one page. A device that pulls `A` and `C` on one page and `B` on the next gives `C = Ops (2)`, then `B = Ops (3)`. Each device pushes its renames, so two devices push different names for one profile. A copy numbered on another device collided again: a device holding `C = Ops (2)` that pulled `B = Ops (2)` made `C = Ops (2) (2)`.

## Decision

- **The group.** A profile named `<name>`, or `<name> (N)` with `N` a number from 2 with no leading zero, is in the group of `<name>`, compared without case. Only the last such suffix counts, so `Ops (2) (3)` is in the group of `Ops (2)`. `Ops (1)` and `Ops (02)` are names of their own.
- **When it settles.** When a pull brings a profile into a group in which two profiles hold one name in any case. A group with no collision is left as it is, whatever numbers its names carry.
- **How it settles.** The lowest id, compared as bytes, of the profiles named `<name>` itself keeps its name. Every other profile in the group, in id order, takes `<name> (2)`, `(3)` and on, with its own spelling of `<name>`. A profile whose name is already the one it takes is not written. Each rename is written as this device's edit.
- Credential and SSH profiles settle by this one rule, at the library adapter's pull.

## Rationale

A device cannot tell a number this rule gave from one a person typed, and a number given on an earlier page or by another device has to count, or the copy collides again. Putting numbered names in their name's group and numbering the group by id makes the result, once a device holds the whole group of profiles made under one name with no number, depend only on that group, not on the page or the device that brought each.

## Consequences

- Every device that holds the whole group gives profiles made under one name with no number the same names, whatever pages brought them. A device that numbered part of the group before the rest reached it can push other names meanwhile, and numbers the group again, the same way, once the rest arrives with a collision.
- Names never stack a second number.
- A profile a person named `<name> (N)` can take another number when a pull brings a second `<name>`. A connection names its profile by id, so nothing it uses changes.
- A number already in the names, one a person typed or a name like `Ops (7)` made on several devices, changes only when its group collides while this device holds it. A device that settled the collision before such a profile arrived keeps its number, and one that held it renumbers it, so two devices can push different names for a while. A rename that reaches a device and collides there renumbers the group again, and once each device holds the whole group they number it the same way, a rename or two later.
- A deletion renumbers nothing: the numbers left keep their gaps until the group collides again.
- When the colliding names carry no number, the keeper is still the lowest id, as in 0075 and 0078, so a device running an earlier build agrees on which profile keeps the name. Two profiles of one numbered name, `Ops (3)`, are numbered from 2 under `Ops` here, where an earlier build kept `Ops (3)` for the lower id and gave the other `Ops (3) (2)`.

## Alternatives considered

- **Settle once per pull, after its last page.** It fixes the page split only. A profile that reaches the server after a device settled its group still gets a number that depends on timing, and a copy numbered elsewhere still stacks a second number.
- **Keep the numbers a group holds and number only the colliding profiles.** The page split still gives different numbers: the first page's copy keeps `(2)` and the second page's takes `(3)`.
- **Number the group whenever a pull brings a profile into it, with or without a collision.** The names would depend only on the group for any names, typed numbers included, but a person's `Postgres` and `Postgres (5432)` would become `Postgres` and `Postgres (2)` on the first pull.

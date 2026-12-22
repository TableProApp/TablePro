# 0147: A move marker holds a connection's driver fields by unit

- **Status**: Accepted; amends 0073 and 0146
- **Date**: 2026-12-22

## Context

[0146](0146-a-duckdb-connection-opens-one-file-on-every-device.md) merges a connection's `additional_fields` in units: `duckdbFilePath`, then `duckdbAllowFileAccess` with `duckdbFileAccessPath`, then the other driver fields. A personal merge reads which side changed each unit against the base both sides last shared.

The first merge after a move off iCloud has no such base. It merges against the move marker of [0073](0073-moves-the-account-choice-and-the-policy-gate-are-settled.md), `{"tag", "fields"}`, which holds one digest per top-level member. `additional_fields` is one member, so a file moved on one side and access given on the other both read as a change to the whole member, and the mover's side won. The file moved on the other side was lost.

## Decision

1. **The marker of a connection gains `units`.** It maps a member the merge splits to one digest per unit, in the unit order the merge uses: `{"additional_fields": [file, access, rest]}`. A unit's digest is the SHA-256 of its entries, sorted by id, as a JSON array. A member absent from the base gives three digests of the empty array.
2. **Against a marker with units, the member merges by unit.** A unit counts as changed on a side when its digest differs from the marker's, and each unit then merges as against a base. A unit both sides changed is contested in team mode and the local side's in personal mode, as in a three-way merge.
3. **A marker without units merges the member whole.** That is a marker an earlier build wrote, a record of another kind, or a `units` entry whose length does not match the units the merge splits.

## Consequences

- **Readable by the previous stable.** The previous stable's `MoveMarker::parse` reads `tag` and `fields` and ignores other members, so a marker this build writes still reads there as before. Records of other kinds keep the two-member shape.
- **No migration.** A marker is written once by the first mover and rides only in the push patch. Markers already on the service keep the whole-member merge for the one merge they serve.
- **One rule for the unit split.** `field_units` in `tablepro-records` splits the member for the marker and for a three-way merge, so the two cannot drift apart.

## Alternatives considered

- **A digest per driver field.** It would merge `duckdbAllowFileAccess` apart from `duckdbFileAccessPath`, so access could end up on a path it was not given for.
- **A second marker member.** Its name would be one more reserved field for every store to strip on a pull, for a digest that belongs to the marker.

# 0127: The designer says what a draft may change

- **Status**: Accepted; amends 0013
- **Date**: 2026-11-29

## Context

The FFI's `TableDesigner` (0013, Through the FFI) plans and runs a draft, but which control may change what lived in the Linux app's `StructureContext`: the engine's capabilities for a table as read, the permissions of a column the draft added, an index's removal, the reading of a typed default and of the next AUTO_INCREMENT. The Windows app needs the same answers and cannot reach the app crate. A draft the engine could not write also came back as one `designer.refused` error with English text, so an app could not word it.

## Decision

- **`ddl::StructureAbilities` holds what an editor may change**, from the dialect and the table as read: the table's capabilities, each column's permissions, an index's or a foreign key's removal, whether a column takes a character set, a typed type's problem, the default as text and as the parser reads it (the loaded text gives back the loaded default), and the numbered column's largest next value. `parse_next_auto_increment` reads the typed field. The Linux structure tab asks it instead of its own copy, with its behavior kept.
- **`TableDesigner::abilities(draft)`** returns them per column and index of the draft, with each refusal as `RefusalTag` and each typed type or default problem as `SyntaxProblemTag`. `character_sets` reads the server's list as a read of its own.
- **`plan` returns a blocked preview** for a draft the engine cannot write, never an error: `SaveBlockerTag` carries the draft problem's code and subject, the refusal with its column and the `DdlOperation` code, the type problem, and the other build errors. `DdlOperation::code` gives each operation a stable name.
- **The plan's gate asks where the review must**: Safe Mode's answer, or Confirm where something is lost or a statement-by-statement engine runs several statements (`ChangeReview::requires_confirmation`). `has_changes` and `statement_by_statement` come with it, and `run` refuses a plan that changes nothing.
- **`TableOptionsInput.next_auto_increment_text`** takes the field as typed; the core reads it against the draft's numbered column and holds the save with the maximum when it is out of range.
- **`CatalogAbilities.create_table`** says whether New Table is offered.
- **A new index's expression keys and predicate are read by the engine's expression parser** before any statement is written, since they go into it as typed: one that is not a single expression, holds a comment or has anything after it is `BuildDdlError::InvalidIndexExpression`. `TableDesigner::expression_problem` gives a form the same check as the user types.
- **An index the draft keeps as read takes the catalogue's own back**, statement included, so a draft read back unchanged plans nothing and a rebuild keeps what the record does not carry.

## Consequences

- A new rule about which change a structure editor offers lands in `StructureAbilities` and reaches both apps.
- An app words every reason a draft is held from typed values; no English text crosses the boundary for it.

## Alternatives considered

- **Port the rules to C#.** Two copies of the same per-engine rules would drift, which 0001 rules out.
- **Keep the error for a draft the engine cannot write.** The app would show the core's English, and a preview could not say why it is empty.

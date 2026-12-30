//! A tab runs Cypher and reads back records.
//!
//! Filled in once the crate builds against the core's Cypher grammar.

#[ignore = "requires docker"]
#[test]
fn an_editor_runs_cypher_and_reads_records() {
    // RETURN 1 AS n reads back one record with the column n = 1; a second
    // statement after a syntax error does not run.
}

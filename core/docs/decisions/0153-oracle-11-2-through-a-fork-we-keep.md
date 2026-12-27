# 0153: Oracle 11.2 works through a fork of the client that we keep

- **Status**: Accepted
- **Date**: 2026-12-27

## Context

The Oracle driver runs on Oracle's own `oracledb` crate, which speaks to 12.1 and later and signs in only with an 11G or a 12C password verifier. The Mac app has worked with 11g from the start, and the Apple apps are to move to this driver. Leaving 11g out would take it away from people who have it.

Oracle's thin drivers leave both out on purpose, in every language, so a pull request there would go nowhere.

## Decision

- **`TableProApp/rust-oracledb`, pinned by revision**, is the released tag plus our commits: protocol 314 and its narrow packets, the shapes 11.2 gives an answer, the 10G verifier, how 11.2 describes an object type, and fixes for every version: a server with small packets, an object type that can't be read, a check that the server knows the password too, and limits on what a server can make the client compute or allocate.
- **The driver keeps one set of dictionary queries.** What 12.1 added is a name in braces, and `catalog/dictionary.rs` says what stands in for it on 11.2.
- **A dialect can build the whole read of a page** (`SqlDialect::page_read`), since 11.2 has no `OFFSET`, and `ROWNUM` can only be used around a sorted query.
- **11.2 is the oldest version.** There is no image of 11.1 to test with.

## Consequences

- Each release of the crate means moving the commits to it and running the suite against 11.2.
- An account with only a 10G verifier signs in with DES and a hash without a salt. The server names the verifier, so a false server can ask for the 10G one from any account and gets something easier to guess the password from. Only TLS with `VerifyFull` rules that out.
- The nightly runs the Oracle suite on 11.2 beside 18 and 21.

## Alternatives considered

- **A separate driver for 11g**: a second copy of everything above the wire.
- **Oracle Instant Client**: a download with its own license, and no build for iOS.
- **`DES` from a crate of our own**: `des` is already in the lock file, for SSH keys.

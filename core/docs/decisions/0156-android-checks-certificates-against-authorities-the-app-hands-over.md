# 0156: Android checks certificates against authorities the app hands over, without revocation

- **Status**: Accepted
- **Date**: 2026-12-28

## Context

Elsewhere the core asks the platform whether to trust a server's certificate, through `rustls-platform-verifier`. MySQL and MongoDB, whose libraries take a list of authorities instead, get the system's list from `rustls-native-certs`.

Neither works on Android. The verifier has no way to add a connection's own CA file, and it panics until a Kotlin class of its own is set up. The version we lock calls a certificate with no OCSP address revoked, which is every Let's Encrypt one ([#221](https://github.com/rustls/rustls-platform-verifier/issues/221)). The version after it downloads revocation lists inside the handshake, and one list has taken tens of seconds ([#264](https://github.com/rustls/rustls-platform-verifier/issues/264)). `rustls-native-certs` finds no authorities, because Android keeps them behind a Java API.

## Decision

- **The app reads the phone's authorities and hands them to the core** through `trust_authorities`, before it makes a `Core`, and again when the phone's store changes.
- **webpki checks every certificate** against those and the connection's CA file. Every engine and sign-in use this one list. MySQL's library adds Mozilla's list to it, as it does on every platform.
- **The core adds no list of its own.** Before the app hands any over, a connection that checks its server's certificate and names no CA file is refused.
- **Revocation is not checked.** The chain, the dates and the name are.

## Consequences

- A certificate whose key was stolen and which its owner revoked is accepted until it expires. Using it takes the stolen key and a place on the network path. Android's own TLS code does not download revocation lists either.
- Certificate transparency is not checked.
- An authority the user or a company adds to the phone counts only if the app's network security configuration lets it into the list the app reads.
- The other platforms are unchanged.

## Alternatives considered

- **The platform verifier, then webpki when a connection has a CA file**: it keeps revocation. It needs two ways to decide trust, and a third for MySQL and MongoDB, and its downloads can hold up a connect for tens of seconds.
- **Mozilla's list, built in**: it ignores the authorities a company adds to its phones, and goes stale between releases.

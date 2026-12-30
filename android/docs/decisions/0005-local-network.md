# 0005: Asking for the local network

- **Status**: Accepted
- **Date**: 2026-12-28

## Context

On Android 17 an app that targets it needs a [permission](https://developer.android.com/privacy-and-security/local-network-permission) to reach the local network. That is where many databases are: on a desk, in an office, on a home server. Without the permission the connect does not fail. It waits until it times out, so a refusal looks like a server that is down.

## Decision

- **Ask when a connection needs it**, the first time a test or a connect goes to a local address, with one sentence that says why. Never at launch.
- **The core says when the system blocked a connection**, with the code `transport.local_network_blocked` and the address. The app then offers the permission, or Settings after a second refusal.

## Consequences

- An address can turn out to be local only after its name is looked up. The question before connecting is a courtesy, and the core's code is what decides.
- With an SSH tunnel, the SSH host is the one that counts. A public one needs no permission.
- An emulator needs the permission too, to reach the computer it runs on.

## Alternatives considered

- **Ask at launch.** One question and no code in the core. People would answer before they know why, and someone whose servers are all public never needs it.
- **Word every timeout as a possible refusal.** It needs nothing from the core. It sends people to Settings when their server is down.
- **Target an older Android.** [0001](0001-toolchain.md) says why not.

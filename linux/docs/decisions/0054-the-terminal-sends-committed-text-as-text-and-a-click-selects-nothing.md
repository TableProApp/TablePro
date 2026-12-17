# 0054: The terminal sends committed text as text, and a click selects nothing

- **Status**: Accepted; amends 0052 and 0053
- **Date**: 2026-12-14

## Context

Review of the terminal after 0052 and 0053 were accepted found three places where they say less than the widget does, or other than it does: text an input method commits, a single click, and what the Flatpak's first host start can and cannot stop.

## Decision

- Text an input method commits goes to the program as text, as GNOME's terminal widget sends it. Every other key goes through the core's key encoder in every mode.
- A click clears the selection and selects nothing; two and three clicks select a word and a line, and a drag selects. This replaces 0052's "one click selects a cell".
- The app sweeps stale client folders when it starts with the module on, again a minute later, and at a client's launch once a minute has passed since the last sweep.

## Rationale

- A program in the kitty keyboard protocol's report-all-keys mode would need the key behind each committed character, which a composed or converted text does not have.
- A click that selected a cell would put that one character on PRIMARY and replace what the user meant to paste elsewhere.
- A folder is too young to sweep for a minute after its client's lock, so a sweep only at the start misses the one the last run left behind.

## Consequences

- A program in report-all-keys mode gets plain text for printable keys typed through an input method, and CSI-u for the rest.
- In the Flatpak, a tab closed while the first host shell of the process waits for the host's environment, up to 10 s, still starts that shell for a moment; it is closed as soon as the start returns.
- A job in the program's process group that ignores SIGHUP outlives its tab once the session helper has reaped the group's leader, since the helper then refuses to signal that group ([core 0134](../../../core/docs/decisions/0134-a-flatpak-terminal-starts-its-program-on-the-host.md)).

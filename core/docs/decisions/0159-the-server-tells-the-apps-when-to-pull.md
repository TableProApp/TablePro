# 0159: The server tells the apps when to pull

- **Status**: Accepted; amends 0044 (Freshness is polling)
- **Date**: 2026-12-29

## Context

[0044](0044-sync-through-one-service-run-by-us-or-on-premises.md) has every app poll: at launch, on foreground, when the network returns, after a push, and every 60 seconds. A teammate's edit so shows up to 60 seconds late, and most polls answer 304. A shorter interval makes more empty calls and still leaves a wait.

0044 turned a stream down for its long connections through customer proxies, and left the door open: "The capabilities answer can add one later." The server now has one, `GET /v2/sync/events`. Its wire format is in the Sync tag's description of the server's `api/v2.json`. This record says what the core does with it.

## Decision

- **The stream is a hint.** `changed` names a scope and nothing else. The engine then runs the pass a poll runs: `GET /v2/sync/scopes` and the pulls. What syncs and what conflicts stay [0051](0051-sync-protocol-and-record-rules.md)'s. Like a journal pass, it diffs only the records the journal named.
- **One stream per engine**, and so one per sign-in. It opens when the scopes body lists `events`, and never while sync is stopped. Nor does it open on a device whose personal data rests and that has no team, since sync is off to that person.
- **The first comment** has to come within 5 seconds of the request. A proxy that holds the answer back shows no other sign. The engine then polls as before and tries again after 10 minutes, since that proxy will do the same again.
- **An open stream slows the poll to 5 minutes.** The stream can miss a change: the server drops events rather than queue them, and a write no trigger covers says nothing. The slow poll bounds how long such a change stays unseen. Five minutes is a fifth of the calls. A longer interval saves little more and leaves a missed change, or a lost seat, unseen for longer. With no stream, the poll keeps the server's `poll_interval`.
- **After a stream ends:**

  | How it ended | Poll | Open again |
  | --- | --- | --- |
  | `shutdown`, `unavailable`, an unknown reason, no `closed`, or 45 seconds of silence | after a random 0 to 30 seconds | with that poll |
  | `token_expired`, `access_changed` | at once | after a random 0 to 5 seconds |
  | `replaced` | at its usual time | once more, after a random 5 to 15 minutes; after a second one, not until sync opens again |
  | Any status but 200 | at its usual time | after a growing wait |

  A stream that never opened, or that ended within 30 seconds, is a failure. Each one doubles the wait on top, from 30 seconds to 30 minutes.
- **`replaced` gets one more try.** The server's contract is not to open again. But a slow request of this device's own can reach the server after the next one did and replace it, and that would cost the stream until the app restarts. Two clients with one sign-in still can't take it from each other in a loop, since the second `replaced` ends it.
- **The poll's usual time without a stream** is the server's `poll_interval`. When a stream ends, the first poll at that pace falls at a random moment within it. A server that lets every stream go would otherwise have all apps poll in the same second from then on.
- **What a signal may cost.** The first one starts a pass at once. Each pass the stream asks for doubles the wait before the next, from 2 seconds to 60, and each minute gone by takes one doubling back. So however often the server speaks, over any stretch of time the stream asks for no more passes than the 60 second poll would have made, and about seven more. Signals that wait become one pass, and one that another pass answered meanwhile starts none. A burst and the echo of the device's own push come under this too.
- **A signal whose pass failed for good asks again after 60 seconds**, and so on until a pass succeeds. With no stream open the poll does that.
- **A stop report goes once per key version** on a pass that a signal or an edit started. The server tells the whole team of every report, even one that says the same again, and so each one would start the next. A full pass still repeats it.
- **A saved secret names its record** in the journal: its connection, or on the Mac its profile. Its envelope goes up with that record's pass, and a password changed alone changes no record. The slow poll would find it up to 5 minutes later.
- **A retry wait holds a signal** as it holds any other wake.
- **Sleep and network.** The timers stop while a device sleeps, so the silence is measured on the wall clock as well. `NetworkBack` drops the stream and opens another within 5 seconds, whatever the wait was.
- **Phones.** An iOS or Android app calls `set_in_front` each time it comes to the front or leaves it. The stream is open only in front, and closed until the first call. Desktop apps count as in front.
- **Dropping a stream drops no token refresh.** The network coming back or the app leaving the front can end an opening while it refreshes the access token. That refresh runs to its end on its own, because a rotated refresh token that is not kept ends the sign-in.
- **What the stream can't do.** A `device_removed` on it ends no sign-in. It asks for a pass, which meets the same answer and locks the device. A line is at most 4 KiB and a stream 4 MiB. The log gets our own codes and reasons, and none of the server's text.

## Consequences

- An edit reaches the other apps about a second after its commit. A device in a scope that changes all the time falls back to the poll's 60 seconds.
- The token lasts 15 minutes and the stream ends with it, so each one costs two passes and an open. With the slow poll that is about a third of the passes of before.
- An old server, one with its streams off and an old app work as under 0044.
- A server unreachable for more than 5 seconds as a stream opens looks like a proxy that holds it back, so its stream comes back up to 10 minutes after it does. The poll goes on meanwhile.
- After a sleep the stream takes up to 15 seconds to notice.

## Alternatives considered

- **WebSocket.** It needs its own sign-in and framing, a new crate and a proxy that passes the upgrade.
- **Long polling.** The same open request, with a new one after every change.
- **Push notifications.** One service per platform, none on Linux, and none for a server with no way out.
- **A pass for every `changed`.** The server may send one every 2 seconds, thirty times the poll.
- **A fixed pause between passes.** Short, it lets a busy scope cost several times the poll. Long, it makes one change after a quiet hour wait for nothing.
- **`sse-stream`, which the AI client uses.** It drops comments, and here a comment is the sign of life.

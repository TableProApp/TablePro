# 0164: People edit a vault's query together, and the server puts the edits in order

- **Status**: Accepted; amends 0044 (Out of scope) and builds on 0056, 0152, 0159 and 0160
- **Date**: 2026-12-31

## Context

[0044](0044-sync-through-one-service-run-by-us-or-on-premises.md) left out CRDTs, a merge of SQL text, and SSE from any sync server. A saved query syncs as one field, so two people who edit it get a conflict and have to pick a side. The maintainer has since decided that people can edit a vault's query at the same time.

Two things are there now that 0044 did not have: a stream from the server ([0159](0159-the-server-tells-the-apps-when-to-pull.md)) and vaults with roles and their own key ([0160](0160-a-vault-has-its-own-people-and-anyone-with-a-seat-can-make-one.md)).

This record covers the merge, which is the crate `core/crates/live-text`, and what the merge asks of the keys, the server and the apps that follow. None of those are built yet.

## Decision

### What people get

- **Edit Together is a button.** Without it nothing is sent.
- **Save stays a person's act.** The live text is a shared draft. The record changes only on Save, as an ordinary sealed write, and an app without live editing sees nothing else.
- **Only a query's SQL** in an encrypted vault, for people whose role writes. Viewers see the saved text.

### The log

- **A log** is the numbered list of batches since a base text. **A batch** is one sealed edit, with `after`: the number of the last batch its writer had seen.
- **The server numbers a batch and does not refuse it for being behind.** Each device adjusts it past the ones its writer had not seen, in the order of the numbers. All take the same steps, so all get the same text. In a simulation with a round trip of 200 ms, a server that refused made one batch in a hundred wait 23 seconds or more. This one took 0.6.
- **A device has one batch on its way at a time,** and sends the same bytes again until it is answered.
- **Batches go up with POST and come down over 0159's stream.** A gap in the numbers means a GET. With no stream the app polls.

### Two inserts at one place

"The one numbered first stands first" cuts words. Two people start in an empty query, and `UPD`, `SEL` and `ATE` get the numbers 1 to 3: the text is `UPDSELATE`. So the order is this:

1. **An insert that goes on right behind its writer's own text stands first.** The batch says so for each insert. Only one person wrote the letter before a place, so two such inserts meet only when the text between them was deleted meanwhile. Then the next rule decides.
2. **Then the session with the smaller UUID,** as a big-endian number.

- The order is total. It uses what is in the batches and never when one arrived, so the text is the same whatever the server numbers first.
- One person's run stays whole while someone else types at the same place, after each has seen the other's text, and when a third person types right between them. Tests play each of these in 500 random orders for every order of the ids.
- An app that lies about rule 1 puts its own text first. Nothing else follows from it.

### What counts as empty

A batch that does not fit takes its number and changes nothing. Every device decides that from the log alone:

- it does not open, or does not read;
- its `after` is before the last mark, or more than 500 batches back;
- it reaches past the end of the text it was written on;
- it would cut a surrogate pair, or take the text over 512 KiB.

The server refuses the second kind before it gives a number. The core has the same rule, because one slip of the server would otherwise split the texts for good. So one broken app can't end a session.

### A batch that comes back

- **A person's own batch that counts as empty is not lost.** It joins the typing not sent yet and is built again on the text as it is now.
- **After two in a row, sending stops.** The text stays on the device, others' edits still come in, and the app gets `Delivery::Stopped` to show. A batch that counts resets the count, and so does taking back everything not sent.
- **A refusal names the first position the server takes a batch from.** The device waits for that text before it sends. Each such refusal needs a new mark, or 500 newer batches, so it can't go round by itself. A refusal that names nothing newer counts as one of the two.

### Marks and snapshots

- **A mark** is an empty batch with `mark` in it. No batch written before it counts after it. A snapshot is the text at a mark, so whoever joins there can place everything that follows.
- **`mark` is inside the sealed batch.** The server gets it next to the batch as well, since it has to refuse. The devices go by the sealed one. Otherwise the server could tell two devices different things and split them.

### The format

- **A log names its format once, when it is made,** and it never changes. This is format 1.
- **An app that doesn't know the format does not join.** It shows the saved query without live editing, as an app from before this does. It never joins and reads the newer batches as empty: the others would read them in full, and the texts would split.
- **Everyone in a log writes and reads that log's format,** a newer app too. A batch in any other is empty for all.
- **A message has one spelling:** its members in a fixed order, no spaces, one escape for each character. An unknown member makes the batch empty, so a new member needs a new format. The limits are part of the format too.
- **`chain(0)` covers the format,** beside the log id and the base text, so the server can't name two formats for one log.

```
batch    {"v":1,"c":[[keep,delete,"insert"],[keep,delete,"insert",1]],"sel":[[anchor,head]],"saving":"<SHA-256>","mark":true}
presence {"v":1,"n":412,"chain":"<SHA-256>","sel":[[anchor,head]],"gone":true}
snapshot {"v":1,"n":400,"chain":"<SHA-256>","text":"...","saving":["<SHA-256>"]}
```

The fourth value of an edit is rule 1 of [Two inserts at one place](#two-inserts-at-one-place). `sel`, `saving`, `mark` and `gone` are left out when there is nothing to say. Hashes are base64url, as in [0056](0056-end-to-end-keys-per-account-and-device.md).

### The text

- **Positions are UTF-16 units,** which the editors on the Mac, Windows, iOS and Android use. Linux converts.
- **An edit that cuts a surrogate pair is widened,** and the app gets what it has to correct in its editor.
- **Line ends are `\n`.** The app converts a text before it opens and a paste before it goes in. A carriage return, NUL and half a pair are refused.
- **Nothing is normalized.** Both ways to write `ế` stay as they were typed.
- **A query over 256 KiB can't be edited together.** People who each stay under it can pass it together, so a merged text may reach 512 KiB. Over 256 KiB a device sends only what makes the text shorter.
- **A paste that does not fit one batch goes in parts.**

### Undo, cursors and storage

- **Each person undoes their own edits only.** The core keeps the inverted steps and moves them past what others do. A step whose text someone deleted is skipped.
- **What two people deleted comes back** when one of them undoes it.
- **A caret stays before text that someone puts right at it,** and a selection keeps its text.
- **A cursor message goes out only when nothing of ours waits for a number,** since its positions are for a numbered text. Typing brings its own caret.
- **After a crash** a device needs the shape of up to 500 batches back, besides its position, text and typing. Otherwise it can't place a batch written before its own position. `Session::state` has it all.
- **Two texts become an edit** by lines, then by words in the lines that changed. Three texts merge when nobody changed the same line. If they did, the person is asked, as today.

## Threat model

Everyone in a session holds the vault's key. The live key and the presence key come from it, per log, with AES-256-GCM as in 0056. The names of the writer, the session, the log and `after` are bound to each batch.

| Who | Can | Can't |
|---|---|---|
| The server, or whoever has its data | See who has which query open, when each person types and about how much, and who saves. Hold batches back or refuse them. Choose the numbers, but not who stands first at one place | Read or change text, cursors or selections. Move, copy or replay a batch. Show two people different histories without the next batch or cursor failing to match |
| A member with a broken or changed app | Write or delete any text in the draft, which their role allows. Put their text first at a place. Make each device spend up to about 0.1 s a batch and 33 MB in all with the largest ones | Crash an app, split the texts or end the session |
| A member together with the server | Write as another member. All hold one key and nothing is signed, as 0152 accepts for records | |
| Someone taken out of the vault | Keep what they saw | Read or write anything sealed after the new key |
| A Viewer | Open batches if the server hands them over, since they hold the key | Get them from an honest server |

- **The name beside a cursor is a label, not proof.**
- **Live SQL is run sooner after it is written than saved SQL.** Run takes the text on screen when the key is pressed. If someone else changed that statement in the last 3 seconds, the app shows it and asks first.
- **A clean merge can be wrong SQL.** Two correct edits can make one wrong `DELETE`. The check above and a note after coming back from offline help. They don't solve it.
- **The People page has to say what the server learns,** since saved queries never told it who reads what.

## What this changes in earlier records

| Where | Change |
|---|---|
| 0044, Out of scope, "CRDTs, ... or a merge of SQL text" | SQL text is merged, in a live session and when three texts differ on different lines. CRDTs and clocks stay out |
| 0044, Out of scope, "SSE, WebSocket, ..." | SSE is in, as 0159 has it. WebSocket, gRPC and push services stay out |
| 0044, Conflict rules, library query | Unchanged for the record. A Save is one writer's ordinary write |

## Consequences

- The crate has no dependencies, no `unsafe` and does no I/O. It is about 2,300 lines, and all of them are ours to keep right. Nobody would notice a wrong merge by looking.
- So the tests hold two versions: the merge, and a slow one that never adjusts an edit and works out each place from every character that ever was. A simulated server with delays, losses, repeats, crashes and people who come late has to leave both with one text. `core/docs/testing.md` says how to run it for longer.
- Someone who comes back after the log is gone gets the merge of three texts, or the conflict sheet.
- When one side changed more than 1,000 lines or words, the difference is one edit of everything between the first and the last change.
- The sealed form, the server's log, the session around it and the apps each come in their own change.

## Alternatives considered

- **yrs.** The best known CRDT for Rust, MIT. It can merge what someone did in weeks offline, if its history is kept forever, which we don't do. It adds 264 KB to the iPhone library against 33 KB for the prototype of this one, and has open reports of panics. An app without live editing saves plain text, so we need the difference of two texts and its merge anyway.
- **automerge, loro, diamond-types.** Larger or not kept up, for the same reasons.
- **A server that refuses a batch written on an old position.** Simplest to write, and see above for how long people wait.
- **Order at one place by number alone.** See Two inserts at one place.
- **Order by session alone.** A third person who types at the end of someone's text while they go on would cut their word, whenever that person's id is the smaller one.
- **An unknown member is skipped.** Two versions of the app could then read one batch differently.
- **A log saved as the query.** Everyone's half-typed line would become the team's query, and each keystroke a version.

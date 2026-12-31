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
- **A device has one batch on its way at a time,** and sends the same bytes again until it is answered. It counts its batches, and the count is sealed in and goes to the server too.
- **A session's id belongs to one sign-in and one open tab.** The server refuses it from anyone but its owner. A device takes a batch for its own by the id and the count together, so another batch under its id is someone else's.
- **The server looks for a repeat before anything else.** A batch it has numbered gets that number again, also after a mark. If it refused the second copy, the text would go in twice. It never answers "repeat" for a count it has not numbered, since the device would then wait for a batch that never comes.
- **Batches go up with POST and come down over 0159's stream.** A gap in the numbers means a GET. With no stream the app polls.

### Two inserts at one place

"The one numbered first stands first" cuts words. Two people start in an empty query, and `UPD`, `SEL` and `ATE` get the numbers 1 to 3: the text is `UPDSELATE`. So the order is this:

1. **An insert that goes on right behind its writer's own text stands first.** The batch says so for each insert. Only one person wrote the letter before a place, so two such inserts meet only when the text between them was deleted meanwhile. Then the next rule decides.
2. **Then the session with the smaller UUID,** as a big-endian number.

- For two inserts between the same two characters the order is total, and it uses only what is in the batches.
- The numbers can still matter when something was deleted there. In `abc`, someone puts `x` before the `b`, someone else `y` after it, and a third person deletes the `b`. If the delete is numbered last, the text is `axyc`. If it is first, `x` and `y` meet at one place, and the ids may put `y` in front. Every device shows the same one.
- One person's run stays whole while someone else types at the same place, after each has seen the other's text, and when a third person types right between them. Tests play each of these in 500 random orders for every order of the ids.
- An app that lies about rule 1 puts its own text first. Nothing else follows from it.

### What counts as empty

A batch that does not fit takes its number and changes nothing. Every device decides that from the log alone:

- it does not open, or does not read;
- its `after` is before the last mark, or more than 500 batches back;
- it would have to pass a batch of its own session. A session waits for its number before it writes the next one, so no honest batch does;
- it costs too much to place: the batches it has to pass, times the edits in it and in all of them, is over a million;
- it reaches past the end of the text it was written on;
- it is in more than 4,096 pieces after it was adjusted, since others typed inside what it deletes;
- it would cut a surrogate pair, or take the text over 512 KiB.

The server refuses the second kind before it gives a number. The core has the same rule, because one slip of the server would otherwise split the texts for good. A mark only has to pass the first two, as it does on the server.

**What a batch costs is looked at before the work.** Without the two rules in the middle, 37 bytes that never count could take each device a second, and 437 of them could follow. Now that is under a microsecond, and the dearest messages take 13 to 14 ms at the median on a busy M-series Mac, with single peaks up to 25 ms. An honest device is a few batches behind, and what comes back is built again on the newest text, where it passes almost nothing.

### A batch that comes back

- **A person's own batch that counts as empty is not lost.** It joins the typing not sent yet and is built again on the text as it is now.
- **After two in a row, sending stops,** also after a restart. The text stays on the device, others' edits still come in, and the app gets `Delivery::Stopped` to show, with a button to try again. A batch that counts resets this, and so does taking back everything not sent.
- **A refusal names the batch and the first position the server takes a batch from.** The device waits for that text before it sends. A refusal of an earlier batch, which can come late, says nothing. Each such refusal needs a new mark, or 500 newer batches, so it can't go round by itself. A refusal that names nothing newer counts as one of the two.

### Marks and snapshots

- **A mark** is an empty batch with `mark` in it. No batch written before it counts after it. A snapshot is the text at a mark, so whoever joins there can place everything that follows.
- **`mark` is inside the sealed batch.** The server gets it next to the batch as well, since it has to refuse. The devices go by the sealed one. Otherwise the server could tell two devices different things and split them.

### When two texts differ

A snapshot is written by a member's app, and nothing else says what the text at that place was. A wrong one, or a mistake in one version of the merge, would split the texts and nobody would notice. So each cursor message has the SHA-256 of the numbered text at its position, inside the seal, and a device compares it when it is at that position too.

- **The app sends one right after joining, ahead of any typing,** when the text has been quiet for a moment, and every 20 seconds. Not only when the caret moves.
- **The hash is not in the log.** In a batch it would be read again by everyone who joins, and one wrong hash would end the log for good.

**When they differ, live editing stops on the device that sees it.** No more batches go out or come in, a restart does not change that, and no text is replaced: the editor keeps what it shows. The app says whose message showed it, but not that this person is wrong. The core can't know that, and two people have no majority.

**The way back is to join again:**

1. The device sends one more cursor message, with its hash and no selections. Otherwise the other one never finds out, and everyone who joins again splits with it.
2. It leaves, and joins as a new session from the newest snapshot and the batches after it. The server ends the old session before the new one may write. From then on it refuses the old one's batches and drops its cursor messages. A late batch would land on top of the text the person put back: `SELECT 1 FROM t FROM t`.
3. If the log's text is not the one the person had, the app shows both. What the person picks goes in as an edit. The rest stays in a loose tab. Nothing is merged by itself here. The app keeps the old session's state until the person has picked.

**The newest snapshot is the text of the log for everyone who joins, also when it is the wrong one.** Then the people who were right split as well, come back by the same snapshot, and have one text again. Their own text is still in their editor, so the mistake is an edit away from being put right. This needs three rules:

- The server takes one snapshot for each mark, the first one, and never replaces it.
- The next one comes with the next mark. Any session whose role writes may send it, except one that has split. As a rule it is whoever sent the last batch.
- A session that joined compares its text with someone's before it writes a snapshot, unless it is alone.

**A wrong snapshot can go unseen.** If everyone with the right text has left, the next person gets the wrong one, and no hash is there to differ. The app tells a person who joins alone from a snapshot that nobody has confirmed this text.

An app that keeps writing wrong snapshots, or wrong hashes, stops the others each time. We take that over a rule that hides a real difference. It could delete the whole draft as well, and here everyone who is there keeps the text in their editor. The owner can take the person out.

### The format

- **A log names its format once, when it is made,** and it never changes. This is format 1.
- **An app that doesn't know the format does not join.** It shows the saved query without live editing, as an app from before this does. It never joins and reads the newer batches as empty: the others would read them in full, and the texts would split.
- **Everyone in a log writes and reads that log's format,** a newer app too. A batch in any other is empty for all.
- **A message has one spelling:** its members in a fixed order, no spaces, one escape for each character. An unknown member makes the batch empty, so a new member needs a new format. The limits are part of the format too.
- **`chain(0)` covers the format,** beside the log id and the base text, so the server can't name two formats for one log.

```
batch    {"v":1,"c":[[keep,delete,"insert"],[keep,delete,"insert",1]],"sel":[[anchor,head]],"saving":"<SHA-256>"}
mark     {"v":1,"c":[],"mark":true}
presence {"v":1,"n":412,"chain":"<SHA-256>","text":"<SHA-256>","sel":[[anchor,head]],"gone":true}
snapshot {"v":1,"n":400,"chain":"<SHA-256>","text":"...","saving":["<SHA-256>"]}
```

The fourth value of an edit is rule 1 of [Two inserts at one place](#two-inserts-at-one-place). `sel`, `saving` and `gone` are left out when there is nothing to say. A mark has nothing beside it. Hashes are base64url, as in [0056](0056-end-to-end-keys-per-account-and-device.md).

**A text saved outside the log comes in without a member of its own.** An app without live editing can save the query while a session is open. One device then sends the difference as a batch, with the hash of the saved text in `saving`. Every device looks for that hash before it does the same, and it means one thing for both uses: this log has that text.

- **The hash says so only when its batch counted.** `Applied::saving` leaves it out otherwise, and so does the list in a snapshot.
- **The server numbers one adoption for each saved version,** by a tag beside the sealed batch, as `mark` is. If it numbered two, the text would be in twice. The device that was too late drops its batch. It never put the change in its own text, so there is nothing to undo.
- **An adoption that did not count can be sent again.** The server can't see that, so the next one for the same tag names the number of the one before, and the server takes it only if that is still the last one. Of two devices that try again, one gets in. A device tries again only after it has seen the first one not count, and once its text has matched someone's.

### The text

- **Positions are UTF-16 units,** which the editors on the Mac, Windows, iOS and Android use. Linux converts.
- **An edit that cuts a surrogate pair is widened,** and the app gets what it has to correct in its editor.
- **Line ends are `\n`.** The app converts a text before it opens and a paste before it goes in. A carriage return, NUL and half a pair are refused.
- **Nothing is normalized.** Both ways to write `ế` stay as they were typed.
- **A query over 256 KiB can't be edited together.** People who each stay under it can pass it together, so a merged text may reach 512 KiB. Over 256 KiB a device sends only what makes the text shorter.
- **A change that does not fit one batch goes in parts.** If the first part would take the text over 512 KiB, what goes away goes first. If others then fill the room, the rest does not go out: `send` says `TooLong`, and the app has to show it, since the others now see the text without that part.
- **A device puts 2,048 edits in a batch at most,** half of what may arrive, since others can split them on the way.

### Undo, cursors and storage

- **Each person undoes their own edits only.** The core keeps the inverted steps and moves them past what others do. A step whose text someone deleted is skipped.
- **What two people deleted comes back** when one of them undoes it, and a second time when the other does too. The second person sees it and can undo that.
- **The list holds 1,000 steps.** Fewer when someone else changes thousands of places in one batch, so that moving the steps past it stays fast.
- **A caret stays before text that someone puts right at it,** and a selection keeps its text.
- **A cursor message goes out only when nothing of ours waits for a number,** since its positions are for a numbered text. Typing brings its own caret.
- **After a crash** a device needs the shape of up to 500 batches back, besides its position, text and typing. Otherwise it can't place a batch written before its own position. `State::write` has it all, with a version of its own. The app stores it before each batch goes out, and stores it sealed, since the query is in it. The order matters: a state from before the batch was built still has that typing as not sent, and the text gets it twice. The device can go on from there, since it counts on behind what the log has under its id.
- **A state from a newer version of the app is kept,** not deleted or written over. Typing that never went out may be in it.
- **The app shows `TooLong`, `Stopped` and `Split`.** In each of them the others don't have what this person sees.
- **An open word of an input method** can make a batch wait: `Session::touches` says whether it would change text there, before it is taken.
- **Two texts become an edit** by lines, then by words in the lines that changed. Three texts merge when nobody changed the same line. If they did, the person is asked, as today.

## Threat model

Everyone in a session holds the vault's key. The live key and the presence key come from it, per log, with AES-256-GCM as in 0056. The names of the writer, the session, the log and `after` are bound to each batch.

| Who | Can | Can't |
|---|---|---|
| The server, or whoever has its data | See who has which query open, when each person types and about how much, and who saves. Hold batches back or refuse them. Choose the numbers, which decide who stands first only where something was deleted | Read or change text, cursors or selections. Move, copy or replay a batch. Show two people different histories without the next batch or cursor failing to match |
| A member with a broken or changed app | Write or delete any text in the draft, which their role allows. Put their text first at a place. Make each device spend 13 to 14 ms a message, 25 ms at worst, and 33 MB in all with the largest ones. Stop live editing for everyone by a wrong hash or snapshot, until they join again. Leave a wrong snapshot that nobody notices, if everyone with the right text has left | Crash an app, end the log, change the text of someone who is there without their editor showing it, or split the texts of people who are there without a cursor message showing it |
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
| 0044, Conflict rules, library query | Unchanged. A Save is one writer's ordinary write, and two versions of the saved record that conflict are the person's to pick from. Three texts are merged only on the way into a live session, never into the record |

## Consequences

- The crate has no dependencies, no `unsafe` and does no I/O. It is about 2,900 lines, and all of them are ours to keep right. Nobody would notice a wrong merge by looking.
- So the tests hold two versions: the merge, and a slow one that never adjusts an edit and works out each place from every character that ever was. A simulated server with delays, losses, repeats, crashes and people who come late has to leave both with one text. The same runs are played with limits of 9 batches, 3 edits and 200 bytes, where batches come back all the time. `core/docs/testing.md` says how to run it for longer.
- Someone who comes back after the log is gone gets the merge of three texts, or the conflict sheet.
- The difference of two texts gives up after 1,000 lines or words that go or come. A changed line is one of each, so that is 500 changed lines. Then it is one edit of everything between the first and the last change.
- The sealed form, the server's log, the session around it and the apps each come in their own change.

## Alternatives considered

- **yrs.** The best known CRDT for Rust, MIT. It can merge what someone did in weeks offline, if its history is kept forever, which we don't do. It adds 264 KB to the iPhone library against 33 KB for the prototype of this one, and has open reports of panics. An app without live editing saves plain text, so we need the difference of two texts and its merge anyway.
- **automerge, loro, diamond-types.** Larger or not kept up, for the same reasons.
- **A server that refuses a batch written on an old position.** Simplest to write, and see above for how long people wait.
- **Order at one place by number alone.** See Two inserts at one place.
- **Order by session alone.** A third person who types at the end of someone's text while they go on would cut their word, whenever that person's id is the smaller one.
- **An unknown member is skipped.** Two versions of the app could then read one batch differently.
- **A log saved as the query.** Everyone's half-typed line would become the team's query, and each keystroke a version.

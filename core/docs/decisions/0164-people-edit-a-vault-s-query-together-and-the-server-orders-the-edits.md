# 0164: People edit a vault's query together, and the server puts the edits in order

- **Status**: Accepted; amends 0044 (Out of scope), 0051 (DPoP) and 0056 (labels, Errors), and builds on 0152, 0159 and 0160
- **Date**: 2026-12-31

## Context

[0044](0044-sync-through-one-service-run-by-us-or-on-premises.md) left out CRDTs, a merge of SQL text, and SSE from any sync server. A saved query syncs as one field, so two people who edit it get a conflict and have to pick a side. The maintainer has since decided that people can edit a vault's query at the same time.

Two things are there now that 0044 did not have: a stream from the server ([0159](0159-the-server-tells-the-apps-when-to-pull.md)) and vaults with roles and their own key ([0160](0160-a-vault-has-its-own-people-and-anyone-with-a-seat-can-make-one.md)).

This record covers the merge, which is the crate `core/crates/live-text`, the encryption, which is in `core/crates/keys`, the session around the two, which is in `core/crates/sync/src/live`, and what they ask of the server and the apps. The macOS and the Windows app use it ([Windows 0070](../../../windows/docs/decisions/0070-editing-a-query-together.md)).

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
- **The server looks for a repeat before anything else.** A session's last batch gets its number again, also after a mark. If the server refused the second copy, the text would go in twice. An older count is refused with `live_count_used`, also with the same bytes. So a session never has two batches on their way, and a device that starts again reads the log to its end before it sends the stored batch. It never answers "repeat" for a count it has not numbered, since the device would then wait for a batch that never comes.
- **Batches go up with POST and come down over 0159's stream.** A gap in the numbers means a GET, and so does an event the device can't read. With no stream the app polls. A sign-in has one stream, so the app opens it again to follow another query, and then with a DPoP proof. The server leaves a query out whose vault refuses the person, and the stream opens for the rest. Its first events name each query left out with the code `not_found`, whatever the reason. The app then reads that log, and its answer says what the person sees. A query left out never comes back into the same stream. The app opens a new one when a later poll of the scopes has `live_editing` for the vault and says it is writable, and then not again until a poll was without them. At every `changed`, a busy vault would make it read every log every 2 seconds. A session that stopped isn't followed any more. An older server refuses the whole stream for one such query. Then the app opens it without any, until it wants to follow others.

### When something goes out

The session has no clock and does no I/O. It says what is due and when to ask again, and the core's runner does it. The server's limits are sized for these rates:

| What | When |
|---|---|
| Typing | Every 500 ms, or every 2 s while nobody else has the query open. At once before a save, when someone opens the query, and when the person leaves |
| A cursor message | 500 ms after the last at the earliest, once the text was quiet for 500 ms. Every 20 s when nothing moved, which is 180 an hour for a query that is only open |
| A mark | After 500 batches that are together as long as the text, after 2,000 or 16 MiB in any case, after a save, and never within 10 s of another. At once under a new key, and the server takes that one |
| A batch the server can't take now | After the time it says, or else 1 s, then twice as long each time up to 60 s |
| The draft | Before a batch goes out, before the first cursor message of a run, and 500 ms after the first change that isn't stored |

Where several devices could do the same thing, such as a mark or bringing in a saved text, each waits a random time of up to 2 s more.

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

- it does not open, or does not read ([Encryption](#encryption) has the rules for that, and for its key version);
- its `after` is before the last mark, or more than 500 batches back;
- it would have to pass a batch of its own session. A session waits for its number before it writes the next one, so no honest batch does;
- it costs too much to place: the batches it has to pass, times the edits in it and in all of them, is over a million;
- it reaches past the end of the text it was written on;
- it is in more than 4,096 pieces after it was adjusted, since others typed inside what it deletes;
- it would cut a surrogate pair, or take the text over 512 KiB.

The server refuses the second kind before it gives a number. The core has the same rule, because one slip of the server would otherwise split the texts for good. A mark has no edits, so only the first two can make it empty, and it moves the window even then.

**What a batch costs is looked at before the work.** Without the two rules in the middle, 37 bytes that never count could take each device a second, and 437 of them could follow. Now that is under a microsecond, and the dearest messages take 13 to 14 ms at the median on a busy M-series Mac, with single peaks up to 25 ms. An honest device is a few batches behind, and what comes back is built again on the newest text, where it passes almost nothing.

### A batch that comes back

- **A person's own batch that counts as empty is not lost.** It joins the typing not sent yet and is built again on the text as it is now.
- **After two in a row, sending stops,** also after a restart. The text stays on the device, others' edits still come in, and the app gets `Delivery::Stopped` to show, with a button to try again. A batch that counts resets this, and so does taking back everything not sent.
- **A saved text that comes back has a wait of its own.** It needs no typing, so it would go again at once. It waits a second, then two, up to a minute, or goes along with typing that goes out before that. Typing, carets and leaving don't wait for it, and nobody is told: the query itself is saved.
- **A refusal names the batch and the first position the server takes a batch from.** The device waits for that text before it sends. A refusal of an earlier batch, which can come late, says nothing. Each such refusal needs a new mark, or 500 newer batches, so it can't go round by itself. A refusal that names nothing newer, or has another reason in the batch itself, counts as one of the two.
- **A refusal about the batch is final.** The server never numbers that session and count afterwards. One that does it anyway can put a piece of text in twice, which people see and can undo. Nothing is lost.
- **"Later" is no refusal of the batch.** The server says it when it can take nothing now: writes are paused, a rate limit, too little storage, a lock it waited too long for, or any 5xx. The device waits as long as `retry_after` says and sends the same bytes under the same count, as if the server were out of reach. It does that as often as it takes and never stops sending for it. The app tells the core which kind it was (`Refusal`).
- **A refusal of the session, the log or the person is not about the batch either.** Someone lost their role, say. A copy still on its way could get a number once they have it back, so this session sends no other batch and its text stays on its way. It goes out again only from a new session:
  1. The new session names the old one, and the server ends that first. The answer says how far the log goes.
  2. The old session reads up to there, without sending. If its batch got a number after all, it takes it as its own. If not, it never will.
  3. The new session joins at the newest snapshot and reads as far. What the old one still has as typing goes in as an edit.

  If the old session can't read that far, or the log has ended, it is as in [When a log ends](#when-a-log-ends). One that came from the draft file asks the person in more cases ([The draft on the device](#the-draft-on-the-device)).
- **A refusal this build doesn't know counts as one about the batch only if it names the batch's count.** The server used the count up then. Any other is "later", since the same bytes may still get a number.
- **A live call's 429 holds back no other call of the sign-in.** It is often about one query, such as too many cursor messages.
- **A mark that came too soon is dropped,** and never counts as one of the two. Otherwise no typing could go out until the server takes the mark, up to 10 seconds. The next mark is a new one. If the server had numbered it after all, it comes in under this session with a count the device no longer waits for. It moves the window as anyone's mark does, and has no text that could be there twice. A batch written before it comes back and is built again.

### Marks and snapshots

- **A mark** is an empty batch with `mark` in it, and with `mark` beside it for the server. No batch written before it counts after it. A snapshot is the text at a mark, so whoever joins there can place everything that follows.
- **Every numbered mark moves the window, also one that doesn't open.** The server refuses what was written before a mark, and it can't tell noise from a good one. If the devices went on by the old window, they would disagree with the server and with whoever joins there. So the devices go by the `mark` beside the batch. It is authenticated and in the chain, so if the server tells two devices different things about it, the next cursor message they compare shows it.
- **A batch that says something else inside than beside it is empty.** The `mark` beside it still counts for the window.
- **Any batch can move the window this way,** and those on their way then come back. A member can do that with good marks too, and what comes back is built again.

### When two texts differ

A snapshot is written by a member's app, and nothing else says what the text at that place was. A wrong one, or a mistake in one version of the merge, would split the texts and nobody would notice. So each cursor message has the SHA-256 of the numbered text at its position, inside the seal, and a device compares it when it is at that position too.

- **The app sends one right after joining, ahead of any typing,** when the text has been quiet for a moment, and every 20 seconds. Not only when the caret moves.
- **It has a count inside the seal,** which goes up by one with each. A device leaves out one that is not above the last from that session. Otherwise the server could show an old caret again as often as it likes, also after the person left.
- **A device that has just joined or started again has no counts yet.** Then the server can show it one old message for each session, until the next one comes.
- **A message about a text the device doesn't have yet waits.** When the batch comes, `Applied::due` hands the message back. The app compares its chain, then gives it to `meet`, as if it had just come. Until then it counts for nothing: two histories can end in the same text. `receive` takes no other batch before that, and there is no snapshot.
- **The hash is not in the log.** In a batch it would be read again by everyone who joins, and one wrong hash would end the log for good.

**When they differ, live editing stops on the device that sees it.** No more batches go out or come in, a restart does not change that, and no text is replaced: the editor keeps what it shows. The app says whose message showed it, but not that this person is wrong. The core can't know that, and two people have no majority.

**The way back is to join again:**

1. The device sends one more cursor message, with its hash and no selections. Otherwise the other one never finds out, and everyone who joins again splits with it.
2. It leaves, and joins as a new session from the newest snapshot and the batches after it. The server ends the old session before the new one may write. From then on it refuses the old one's batches and drops its cursor messages. A late batch would land on top of the text the person put back: `SELECT 1 FROM t FROM t`.
3. If the log's text is not the one the person had, the app shows both. What the person picks goes in as an edit. The rest stays in a loose tab. Nothing is merged by itself here. The app keeps the old session's state until the person has picked.

**The newest snapshot is the text of the log for everyone who joins, also when it is the wrong one.** Then the people who were right split as well, come back by the same snapshot, and have one text again. Their own text is still in their editor, so the mistake is an edit away from being put right. This needs these rules:

- The server takes one snapshot for each mark, the first one, and never replaces it.
- The next one comes with the next mark. Any session whose role writes may send it, except one that has split.
- **Every app is ready to send one at anyone's mark, not only at its own.** The server takes a mark every 10 seconds at most, so a member who sends one each time leaves no room for anyone else's, and may never send a snapshot. Whoever sent the mark sends it at once. The others wait 2 to 5 seconds, each a random time, and send theirs if the stream has not named one by then. The text and the chain have to be taken right at the mark, before the next batch goes in.
- A session that joined compares its text with someone's before it writes a snapshot, unless it is alone. Only a cursor message that opened and names a number this session has the text of counts (`Met::Same`), and `snapshot_text` gives nothing before that. It says that someone else has this text, not that the text is right.

**A wrong snapshot can go unseen.** If everyone with the right text has left, the next person gets the wrong one, and no hash is there to differ. The app tells a person who joins alone from a snapshot that nobody has confirmed this text. It doesn't when their own tab showed the same text before.

**A device that joins reads 64 MiB after the snapshot at most.** An honest log has a mark after 16 MiB, or a few more where the mark has to wait, and only the server says where the log ends. Past it, joining fails as with a snapshot that doesn't open.

**A snapshot that doesn't open or doesn't read keeps newcomers out.** It is the first one for its mark, so it stays. The people who are there go on and don't notice. A newcomer gets in when a good one follows at a later mark. If nobody is left who has the text, that never comes, and only the end of the log helps. A member who sends a mark and a bad snapshot every 10 seconds can keep newcomers out for as long as they go on, since they know first that their mark has its number. Saving still works. The app says that the query can't be joined, and offers an Owner or Admin of the vault to [start over](#when-a-log-ends).

An app that keeps writing wrong snapshots, or wrong hashes, stops the others each time. We take that over a rule that hides a real difference. It could delete the whole draft as well, and here everyone who is there keeps the text in their editor. The owner can take the person out.

### Encryption

It is in `core/crates/keys/src/live/`, with the primitives and the encoding of [0056](0056-end-to-end-keys-per-account-and-device.md): AES-256-GCM, HKDF-SHA256, SHA-256, `LP`, and padding before a message is sealed. The test vectors are in `core/crates/keys/vectors/live.json`. They have every input and result, each field changed alone, and whole logs with what each batch counts as.

**What everything is bound to.** Both keys of a log, each message in it and the start of its chain name

```
context = LP(origin) || scope || LP(kind) || LP(record id) || LP(log id) || u32(format)
```

- **`scope` is the vault's,** with the vault's own id (0160). A batch from one vault fails in another of the same team.
- **The suite comes before the context,** right after the label, as everywhere since 0056. A log has one suite from its start to its end: that of the vault's key version it began under. When a vault moves to another suite, its logs end and new ones start.
- **"I have this open" has no log,** so its context has the id of zeros and format 0. Only a cursor message can be made there.

**A device takes a key and its suite from a version record it has verified,** as 0056 says, never from the server or from what came with a message. The name in a message's `suite` is only compared: if it is another one, the device takes nothing. `open_batch` asks the caller for each version and gets a key, "not yet", or "another suite".

**Accepted:** a server can send the vault's next key version and leave out its signer's certificate. That raises no alert, so the device goes on under the key it has. The server could hide the version as well (0056).

**Two keys for each log.** With `VK_kv` the vault's key at version `kv`:

```
live key     = HKDF(VK_kv, LP("tablepro/v1/live-key")     || LP("tp1") || context)
presence key = HKDF(VK_kv, LP("tablepro/v1/presence-key") || LP("tp1") || context)
```

**The clear fields are authenticated.** `chain(after)` is the only one the server doesn't get by name.

| Message | Key | AAD, after its label, `LP("tp1")` and the context |
|---|---|---|
| Batch, `tablepro/v1/live` | live | `u32(kv) \|\| head \|\| LP(chain(after))` |
| Snapshot, `tablepro/v1/live-snapshot` | live | `u32(kv) \|\| LP(account) \|\| LP(session) \|\| u64(n) \|\| u32(log_kv)` |
| Cursor message, `tablepro/v1/presence` | presence | `u32(kv) \|\| LP(account) \|\| LP(session)` |

```
head = LP(account) || LP(session) || u64(count) || u64(after) || u8(mark) || adoption
adoption = u8(0), or u8(1) || LP(SHA-256(change tag)) || u64(number of the last batch that adopted it, 0 for none)
```

- **A batch's number is not in it,** since the writer doesn't know it yet. A batch that is numbered twice opens twice, and then counts as empty: it would have to pass a batch of its own session.
- **A cursor message has its count, place and hashes inside the seal only.** The server needs none of them.
- **At most 2^32 messages go under one key,** the limit for random nonces in AES-GCM. The presence key gets the most. With 20 people who each send 10 cursor messages a second, that is 200 a second, and 2^32 of them take 248 days. Each log and each key version has its own key, so nobody gets there by using the app, and nothing counts the messages.

**The chain** says which history a device was told:

```
chain(0) = SHA-256(LP("tablepro/v1/live-log")   || LP("tp1") || context || LP(SHA-256(base text)))
chain(n) = SHA-256(LP("tablepro/v1/live-chain") || LP("tp1") || LP(chain(n-1)) || u64(n) || head
                   || u32(kv) || LP(nonce) || LP(ct))
```

- **Every numbered batch is in it, also one that doesn't open,** with all its clear fields. So the server can't tell two people different things about such a batch either.
- **A batch opens only for someone with its writer's history.** For everyone else it counts as empty. That alone is no alarm: one member can make a batch that opens for nobody, and if that stopped the devices, it would end the log for good.
- **The cursor message is the alarm.** It has `n` and `chain(n)`. If they differ, the error is `keys.forked`, and the app calls `Session::forked`. The session then stops as it does for another text, also after a restart, and the way back is that of [When two texts differ](#when-two-texts-differ). A device sends a cursor message as soon as it meets a batch that doesn't open. It can compare back to the last mark, or 500 batches.
- **A cursor message that doesn't open, or is under an older key than the newest, is not compared.** Nothing stops, since anyone who can send could make one.
- **The server can keep two people from ever being compared.** It holds back everything one of them sends, and to each the other looks gone. Or it holds each cursor message until its reader has passed a later mark. Then there is nothing left to compare it with, on either side. No caret moves then, and what one of them writes counts as empty for the other.
- **So the app says when someone hasn't been compared for a while.** `Session::compared_at` has the newest number at which a person's history was the same as this device's. It is gone after a restart. If it is missing or behind this device's place for minutes, and messages under that name keep coming, the app says that nothing confirms they see the same text. A batch that counts as empty is such a message, and so is a cursor message that came too late to compare.

**What a numbered batch counts as,** in this order. Each answer follows from the log since the last mark, so someone who joined there gives the same ones:

1. A gap in the numbers, a body of a length no writer makes, another name in `suite`, or a number over 2^53-1 is the server's fault. The device takes nothing and asks again. **The server must refuse such a batch before it gives a number,** or nobody gets past it.
2. `after` before the last mark or more than 500 back: empty. It isn't opened, since a newcomer couldn't. `after` past the end of the log is empty too: its writer was told another history.
3. `kv` below that of a batch that opened before it: empty. **The key version never goes down in a log.** A version that is only claimed raises nothing.
4. The version belongs to another suite than the log's: empty. The version record says so, which is the same for everyone. A build that doesn't know that suite can't verify the record, and the server could have made it up. So it waits as under 5, and the app asks for an update.
5. The device doesn't have that version yet: it waits and gets its keys. It is not empty, because others can read it. That goes for a version the vault never had too. A device can't tell it from one that is new, and if one device called it empty and another waited, their texts would split. After an account's keys start over, someone may never get the old one, and can join again once there is a snapshot under the new one.
6. It doesn't open, or its padding is wrong: empty.
7. The `mark` beside it is not the one inside: empty.

If it is a mark, the window moves in each case from 2 on, once it has its number here.

**A snapshot says which key version the log had reached,** as `log_kv`. Without it a newcomer would take a batch under an older key that the others leave out. A snapshot can be under a newer key than the log, never an older one.

- **A snapshot under an older key than the device's newest opens, and says so.** Someone who is out of the vault by now can have made it, with the log after it. Right after a key change an honest one is under the older key too, and refusing it would keep people out until the next mark. So the app shows the difference to the saved query first, and the person decides.
- **Until then that device sends no mark and no snapshot.** Under the new key they would take the warning away for whoever joins next, and a made-up text would look like any other. `LiveChain` refuses to seal either with `keys.session` before `person_decided`, also after a restart. The app looks at `is_undecided` before it makes a mark. This goes before the rule below to send both at once under a new key.
- **Only a snapshot that opened can be joined from.** Its number and `log_kv` come from the head that was authenticated with it.
- **Whoever starts a log joins it first, then sends the snapshot at 0.** The server makes the log's id, and both the snapshot's key and `chain(0)` need it. Until the snapshot is there, nobody else can join. A device that joins there works out `chain(0)` from the text itself and refuses another one with `keys.forked`.
- **Until the server has it, that snapshot is owed.** It goes out whatever the stream and the reads say meanwhile, and again after a refusal or no answer. A read before then only gets `live_starting`, so the device makes none. An app that quit in between sends it when the query opens again.
- **If it never comes, someone else starts afresh.** After 30 seconds the server lets another account make a new log, and after a minute anyone. Whoever joins asks every 1.5 seconds for about 38 seconds, and is then told that somebody else is starting it.
- **Somebody shows as here for 45 seconds after their last message.** Whoever leaves says so and goes at once. Somebody the server cuts off can't, and goes when that time is over. A session that stopped shows nobody from then on, since it hears from nobody.
- **Joining has an end in every case.** After 45 seconds without the others' text, the app says what the last call was refused with and offers to try again. The session keeps trying too.
- **In a later snapshot the chain is its writer's word,** like the text. If it is wrong, nothing written later opens for the people who join by it, and the first cursor message they compare shows it.

**When the vault's key changes,** the first device with the new key sends a mark and a snapshot under it at once, unless it is still [undecided](#encryption) about an older one. From that mark on, nothing under the old key counts. Until then, a person taken out of the vault can still write if the server helps them. So a device that gets a new key asks for the log's end once more. An honest server numbers nothing under an older key after that answer. If one comes that would still count, live editing stops on this device, and the batch is not taken. A batch under an older key from before that answer counts, and the app says that someone who is out by now can have written it. A cursor message is in no log, so each device refuses one under a key older than its newest, with `keys.stale`.

**The device stores the chains since the last mark,** 16 KB at most, with a format number of their own, their position and a hash of the log's context. They go in the same write as `State`: either is useless at another place in the log than the other. Chains of another log or another position are refused with `keys.mismatch`.

**A key and its version are one value,** made from the version record and the key, which has to match the record. A batch sealed with the wrong number would be empty for everyone. One opened with the wrong key would be empty for that device alone, and its text would split. So opening checks the version and the vault too.

**What the server needs for this:**

- It gets a batch's clear fields, with `mark` and the adoption, checks that account and session are the sender's, and shows each field as it came.
- It checks `kv` against the vault's current version in the same transaction that gives the number, and refuses any other. That is an ordinary refusal, and the device seals its typing again under a new count.
- **If a batch got a number that should never have had one, the server ends the log.** That goes for a `kv` the vault never had and for everything under 1 above. The devices go on as in [When a log ends](#when-a-log-ends).
- **For a mark above 0, a snapshot's `log_kv` has to be the version of that mark.** Anything else is `validation_failed`. A mark that opens always gives that. The first mark under a new key may not open. The devices then still have the older version, and that mark gets no snapshot from them. The next mark does.
- **While a key change is due, it takes no cursor messages either,** and answers `rotation_due` as for a batch. Nobody is compared until the key has changed.
- **It closes the event stream with `access_changed`** when the device's key is no longer on the account.
- **A full log whose snapshot came in time has not ended.** The batch gets `rate_limited`, not `live_gone`, and the device sends it again.
- A sealed batch is up to 350 KB in base64. A snapshot can reach 4.2 MB, because an escaped character takes up to six bytes, so its route needs a limit of its own: 4.5 MB for the JSON of the sealed fields. The reader has the same one, above that of a record, and nothing larger is sealed. A cursor message is under 3 KB.
- **A save goes before the live calls that come after it.** Each live call shares a lock on the vault's scope with the others, and a save takes it alone. With Postgres's row lock only, new live calls passed a save that waited. With four callers that each held it for 20 ms without a pause, a save waited up to 2.8 s, and nothing set an upper bound. So both take an advisory lock first, which queues. The longest wait in the same test was then 63 ms.
- **A live call's transaction lasts 900 ms at most, and a wait for a lock in it 600 ms.** Past either, the server answers "later" and has changed nothing. If the server's process hangs in the middle of a live call, a save goes on after 0.94 s.
- **While live editing is on for any team, every scope takes that lock,** personal ones too. It adds about 0.1 ms to a push of 5.7 ms. When the server's setting for it names no team, the lock is not taken.
- **Whoever locks several scopes takes them in the order of their ids,** as before. A test runs removals, key changes, saves and live calls at once, and none may end in a deadlock.

### When a log ends

A server restored from a backup would give out numbers again that some devices have already seen, under the same log id. So **every log ends at a new epoch** ([0051](0051-sync-protocol-and-record-rules.md), Epochs). The server deletes all logs, snapshots and cursor messages when it starts one, and a log made after that has a new id. The log id is in every key, so nothing from before opens in it.

A log can also end without a new epoch:

- The query was deleted.
- It has 50,000 batches and no snapshot that covers them.
- An Owner or Admin of the vault ended it to start over. That is in the audit log.
- The server had to give it up, or nobody wrote in it for 7 days.

So a member can end a log, by the first two. No text on a device goes away with it.

A device that was away longer than the server keeps the batches gets the same answer, since it can't be brought up to date. The rest is the same in each case.

**How a device notices.** Every answer about a log, and each of its events on the stream, names the epoch. The device stores the epoch its log is from beside its `State`. When it reads another one, its log has ended, whatever else the server says. It sends nothing more to that log and takes nothing more from it. A log has also ended when the server says so, or doesn't know it any more.

**What happens to the text.** The editor keeps it, with all typing in it, and the app keeps the old `State` until the rest is settled. A batch that was on its way counts as typing that was not sent.

1. The first device to come back starts a new log from the text that was numbered on it, so the draft goes on. Its own typing not sent yet goes in as the first edit.
2. The next one compares its own numbered text with the new log's text at number 0. If they are the same, it joins there and its typing not sent yet goes in as a batch built on 0, before it reads the others. Nobody has to do anything. A session from the draft file doesn't do this if the new log has a batch from its account ([The draft on the device](#the-draft-on-the-device)).
3. If they are not, or a mark has passed since, so that nothing built on 0 counts, the app shows both, and what the person picks goes in as an edit, as after a split. The old log may have had batches the first device never saw. A merge would take those for deleted text.

After a restore, what only the server had is gone. A draft is not promised to outlive one, and saved queries come back as 0051 says.

### The format

- **A log names its format once, when it is started,** and it never changes. This is format 1.
- **The server starts no log in a format it doesn't know,** and answers with the newest one it takes. So a new version of the merge needs a server release first, and an app goes on writing the older format for a server that has not had it.
- **An app that doesn't know the format does not join.** It shows the saved query without live editing, as an app from before this does. It never joins and reads the newer batches as empty: the others would read them in full, and the texts would split.
- **Everyone in a log writes and reads that log's format,** a newer app too. A batch in any other is empty for all.
- **A message has one spelling:** its members in a fixed order, no spaces, one escape for each character. An unknown member makes the batch empty, so a new member needs a new format. The limits are part of the format too.
- **`chain(0)` covers the format,** beside the log id and the base text, so the server can't name two formats for one log.

```
batch    {"v":1,"c":[[keep,delete,"insert"],[keep,delete,"insert",1]],"sel":[[anchor,head]],"saving":"<SHA-256>"}
mark     {"v":1,"c":[],"mark":true}
presence {"v":1,"count":31,"n":412,"chain":"<SHA-256>","text":"<SHA-256>","sel":[[anchor,head]],"gone":true}
has open {"v":1,"count":1,"gone":true}
snapshot {"v":1,"n":400,"chain":"<SHA-256>","text":"...","saving":["<SHA-256>"]}
```

The fourth value of an edit is rule 1 of [Two inserts at one place](#two-inserts-at-one-place). `sel`, `saving` and `gone` are left out when there is nothing to say. A mark has nothing beside it. Hashes are base64url, as in [0056](0056-end-to-end-keys-per-account-and-device.md).

**"I have this open" is the message `has open`.** It needs no log, no text and no place, since most people who look at a query never start a session. A tab picks a new session id for it each time it opens the query, so its count starts at 1 and nothing is stored. With `gone` the person closed it. The app also lets it run out by itself, since a tab can close without a word, and the server can show an old one to someone who has just come.

**A text saved outside the log comes in without a member of its own.** An app without live editing can save the query while a session is open. One device then sends the difference as a batch, with the hash of the saved text in `saving`. Every device looks for that hash before it does the same, and it means one thing for both uses: this log has that text.

- **The hash says so only when its batch counted.** `Applied::saving` leaves it out otherwise, and so does the list in a snapshot.
- **The server numbers one adoption for each saved version,** by the saved record's change tag, which stands beside the sealed batch as `mark` does. If it numbered two, the text would be in twice. The device that was too late drops its batch. It never put the change in its own text, so there is nothing to undo.
- **The log's first text has its hash there too,** in the snapshot at 0. So the list says from the start which saved texts this log has.
- **Each device looks at the saved query when it opens it, goes on after a restart or joins again,** once it has read the log to its end. The log lives on for days after the last one left, and an app without live editing can save meanwhile. If the hash isn't in the list and the texts differ, there is nothing to merge from, so the person picks. Without this their next Save would take the other change out of the query.
- **Saved texts come in one after the other,** each merged from the one before it. A newer one never takes the place of one that still waits: it was made over that one, and its own difference doesn't show what that one changed. Once the person has to pick, they pick between the log and the newest.
- **A device waits 2 to 4 seconds before it brings one in.** A save from this log and the batch that names it come over two ways, and the batch may be the later one.
- **A saved text whose hash is further back than that of the newest saved one** means that someone went back to it, as with a version from the history. The person picks. At opening this can't be told from a device that is a little behind, so nothing is asked then.
- **An adoption counts as its content says.** The tag beside it changes nothing about that. Its writer may have left out the hash, named another one, or sent a mark, and then the batch is an ordinary edit or a mark that has used up the tag.
- **An adoption that did not bring in the saved text can be sent again,** whatever the reason: the last one for that tag has its number, and the saved text's hash did not count with it. The server can't see that, so the next one for the same tag names the number of the one before, and the server takes it only if that is still the last one. Of two devices that try again, one gets in. Every device sees the tag and that number, and both are authenticated and in the chain. A device tries again only after it has seen that of the last one, and once its text has matched someone's. `adopt` gives nothing before that.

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
- **After a crash** a device needs the shape of up to 500 batches back, besides its position, text and typing. Otherwise it can't place a batch written before its own position. `State::write` has it all, with a version of its own. The app stores it before each batch goes out, [sealed](#the-draft-on-the-device), since the query is in it. The order matters: a state from before the batch was built still has that typing as not sent, and the text gets it twice. The device can go on from there, since it counts on behind what the log has under its id.
- **The sealed batch is stored in the same write,** with its clear fields, and the same bytes go out after a crash. They can't be made again. `send` gives nothing while a batch is on its way, and once a mark has passed, the chain the batch was sealed on is gone and sealing fails with `keys.session`. Without the bytes the device can only wait for a number that may never come.
- **The app also stores it before the first cursor message each time it runs.** The state has the end of a block of 2^32 counts, and the next run starts the next block. If it was not stored, the others would take the next run's messages for old ones until its count passes the last.
- **A state from a newer version of the app is kept,** not deleted or written over. Typing that never went out may be in it.
- **The app shows `TooLong`, `Stopped` and `Split`.** In each of them the others don't have what this person sees.
- **An open word of an input method** can make a batch wait: `Session::touches` says whether it would change text there, before it is taken.
- **Two texts become an edit** by lines, then by words in the lines that changed. Three texts merge when nobody changed the same line. If they did, the person is asked, as today.

## Threat model

Everyone in a session holds the vault's key, and both keys of a log come from it. [Encryption](#encryption) says what each message is bound to.

**Nothing proves who wrote a batch or a cursor message.** Everyone who holds the vault's key can seal one under any name, a Viewer too, and it gets into the log if the server helps. Batches are not signed. So:

- the app says "a message under Ana's name", never that Ana wrote it;
- a name from a live session never goes into the history of a query or the audit log. Those name who saved.

| Who | Can | Can't |
|---|---|---|
| The server, or whoever has its data | See who has which query open, when each person types and about how much, and who saves. Hold batches back or refuse them. Choose the numbers, which decide who stands first only where something was deleted. Show an old cursor message once to a device that has just joined or started again. Keep two people apart by holding back everything between them. Show two people different histories for as long as it holds each cursor message back until its reader has passed a later mark. The app can only say that they haven't been compared for a while | Read or change text, cursors or selections. Make a moved, copied or repeated batch count. Show two people different histories once a cursor message gets through in time |
| A member with a broken or changed app | Write or delete any text in the draft, which their role allows. Put their text first at a place. Make each device spend 13 to 14 ms a message, 25 ms at worst, and 33 MB in all with the largest ones. Stop live editing for everyone by a wrong hash or snapshot, until they join again. Keep newcomers out with a snapshot that doesn't open, until a good one follows at a later mark or the log ends. End the log, by deleting the query or with 50,000 batches and no snapshot. Leave a wrong snapshot that nobody notices, if everyone with the right text has left | Crash an app, take the text off anyone's device, stop a Save, change the text of someone who is there without their editor showing it, or split the texts of people who are there without a cursor message showing it |
| A member together with the server | Write as another member. All hold one key and nothing is signed, as 0152 accepts for records. Show someone who joins alone a log that they made up | |
| Someone taken out of the vault | Keep what they saw. With the server's help, write into a log until its first batch under the new key, or make up a snapshot and a log under the old key for anyone who joins alone. Someone who has the new key is told that the snapshot is under an older one, and sees the difference to the saved query | Read anything sealed under the new key, or write into a log after its first batch under it |
| A Viewer | Open batches if the server hands them over, since they hold the key. With the server's help, write under anyone's name | Get or send a batch through an honest server |

- **Live SQL is run sooner after it is written than saved SQL.** Run takes the text on screen when the key is pressed. If someone else changed that statement in the last 3 seconds, the app shows it and asks first.
- **A clean merge can be wrong SQL.** Two correct edits can make one wrong `DELETE`. The check above and a note after coming back from offline help. They don't solve it.
- **The People page has to say what the server learns,** since saved queries never told it who reads what.

### The draft on the device

`core/crates/sync/src/live/` keeps what a device needs to go on with a session after a restart: `State`, the chain, the log with its epoch, the hashes of the last saved texts, and the batch on its way. One file for each account, one row for each query, written in one transaction.

**It is a file of its own.** The state file of [0054](0054-one-sync-engine-in-the-core-for-tablepro-sync-and-icloud.md) writes its anchor to the device's key store with every commit, which is too much for two batches a second. That anchor is there to show an old copy of the file. An old draft shows by itself: the device reads the log to its end before it sends anything, and finds its own later batches there.

**An old draft never sends its typing by itself.** Someone who restores the folder from a backup while the key is still in the key store puts such a draft back. What it holds as not sent may have gone out since, and would be in the text twice. So nothing in it goes out in these cases. The app shows both texts, as when a log has ended, and the person picks.

- **The log has a batch of this session with a higher count than the draft knows.** This is looked at in every session, also one that was never closed.
- **The server had ended the session before the new one named it.** Another session may have taken the typing over then. The answer to the new session's request says it in `had_ended`, and an answer without that counts as yes. The old session reads no further, so what it shows is what the person had.
- **The log ended, and the new one has a batch from this account.** That may be the typing.

The last two are only for a session that came from the draft file. It counts as one until it has read the log to its end without a higher count and the server has then taken a cursor message from it. An ended session gets a refusal for that. A number for a batch says nothing: one that went out before gets its number again, also after the session ended. Opening the query offline and typing for an hour changes nothing either. A crash after the new session's request and before its first draft is stored asks too, once more than needed.

**Known limit:** a virtual machine that is set back while the app runs puts back a session that didn't come from the file. If its typing went out under a new session meanwhile, it is in the text twice. People see that and can undo it.

**One process has the file.** A lock file beside it is taken before the key is read or made, and before a draft is erased. Without it, two processes that start at once each make a key, and the draft of one never opens again. The second one gets `sync.state.busy`. The lock file is empty and stays. A session takes it before it starts, joins or goes on, and keeps it until the app closes the drafts. So no two apps go on from one draft.

**The key** is 32 random bytes for each account, in the device's key store with the keys of 0056. It never leaves the device, and the first draft makes it. It is not derived from the vault's key, since a draft has to open after that key changed, and typing must not be lost when this person is taken out of the vault.

```
AAD = LP("tablepro/v1/live-draft") || LP("tp1") || LP(origin) || LP(account) || scope || LP(kind) || LP(record id) || u32(row format)
```

- **AES-256-GCM under a random nonce,** padded as every message. At 10 writes a second without a pause, 2^32 of them take 13 years.
- **Someone who reads the disk learns** which queries of which vaults have a draft, how long each is after padding, when the file was last written, and about how often: the WAL keeps each written copy of a row until the next checkpoint. The name of the file is a hash of the server and the account. The row's format is readable too: each row opens under its own, and a build keeps the row of a later one.
- **A row moved to another query, account or server doesn't open.** Someone who can write to the disk can still put back an older row, or delete the file.

**What can't be opened is no draft.** That goes for a lost key, a changed row and a file that is no database. The query opens, the log gives the text, and typing that had no number is gone. A changed row takes no other with it. After a lost key or a broken file the next draft starts a new file. A key store that is only locked or away is an error, and nothing is written over.

**A draft that opens but doesn't go on is not thrown away.** If a later build wrote its state, the query doesn't open here and the row stays. If its session can't go on for another reason, the query opens from the log and the person gets the text with their typing in it, in a tab of its own.

**While the person's text waits for a tab of its own,** the row keeps the old session, with that text. The new session is stored only after the app says that the text is kept. Leaving, closing the app and the question at Sign Out go by the old one until then.

**The app says so only once a tab has the text, and the tab is in the app's own session file.** If no tab can be made, because the connection is going away, say, the app leaves the session and changes nothing in the editor. The row stays, and the next one gets the same text.

**One session of a query at a time in an app.** Two would go on from one draft, and both would send what it holds as not sent. While one that left still sends, for 8 seconds at most, the next one waits. While one runs, opening gives `sync.live.open_here`, and the app brings that tab to the front.

**Typing that can't go out any more is offered,** not only before Sign Out: when the vault is lost, the role only reads now, the vault takes no writes or has no live editing any more, or the query was deleted. Opening the query is refused then, so nobody would see it.

**When a draft goes:**

- When the person leaves the session and nothing of theirs waits for a number: the row.
- When the vault is lost: its rows, after the person was offered what never went out.
- At Sign Out and when the account is removed: the key first, then the file. If there is typing that never went out, the person is asked before, as about unsent changes. Sign Out writes down that the key goes, together with the account's other keys, so one that is cut off leaves no draft that opens. A query that was still opening then doesn't open, and makes no new key or row.
- Not when the server put the account on a new device row: the next sign-in goes on with the drafts.

An app that never edits together has no such file and no such key.

## What this changes in earlier records

| Where | Change |
|---|---|
| 0044, Out of scope, "CRDTs, ... or a merge of SQL text" | SQL text is merged, in a live session and when three texts differ on different lines. CRDTs and clocks stay out |
| 0044, Out of scope, "SSE, WebSocket, ..." | SSE is in, as 0159 has it. WebSocket, gRPC and push services stay out |
| 0051, DPoP, each `jti` is kept | Not for a cursor message. One goes out up to 10 times a second, and the count inside its seal shows a repeat |
| 0056, labels and Errors | Eight labels, for the keys, messages and chain of a log and for the draft on a device. `keys.forked`: someone was shown another history of this log, or lies |
| 0044, Conflict rules, library query | Unchanged. A Save is one writer's ordinary write, and two versions of the saved record that conflict are the person's to pick from. Three texts are merged only on the way into a live session, never into the record |

## Consequences

- The crate has no dependencies, no `unsafe` and does no I/O. It is about 3,000 lines, and all of them are ours to keep right. Nobody would notice a wrong merge by looking.
- So the tests hold two versions: the merge, and a slow one that never adjusts an edit and works out each place from every character that ever was. A simulated server with delays, losses, repeats, crashes and people who come late has to leave both with one text. The same runs are played with limits of 9 batches, 3 edits and 200 bytes, where batches come back all the time. `core/docs/testing.md` says how to run it for longer.
- Someone who comes back after the log is gone gets the merge of three texts, or the conflict sheet.
- The difference of two texts gives up after 1,000 lines or words that go or come. A changed line is one of each, so that is 500 changed lines. Then it is one edit of everything between the first and the last change.
- The keys crate tests its part together with the merge, so it has `live-text` as a dependency of its tests only.
- The server's log, the session around the merge and the apps each come in their own change.
- **Known limit:** a snapshot is read into a tree of JSON values before anything in it is checked. A hostile body of 4.5 MB can take 100 to 150 MB for that moment.

## Alternatives considered

- **yrs.** The best known CRDT for Rust, MIT. It can merge what someone did in weeks offline, if its history is kept forever, which we don't do. It adds 264 KB to the iPhone library against 33 KB for the prototype of this one, and has open reports of panics. An app without live editing saves plain text, so we need the difference of two texts and its merge anyway.
- **automerge, loro, diamond-types.** Larger or not kept up, for the same reasons.
- **A server that refuses a batch written on an old position.** Simplest to write, and see above for how long people wait.
- **Order at one place by number alone.** See Two inserts at one place.
- **Order by session alone.** A third person who types at the end of someone's text while they go on would cut their word, whenever that person's id is the smaller one.
- **An unknown member is skipped.** Two versions of the app could then read one batch differently.
- **A batch that doesn't open stops the device.** It finds two histories one message sooner. It also lets one member end a log for everyone, with one batch of noise.
- **Batches signed by their writer.** Then a member could not write as another with the server's help. 0152 took the same for saved records, which are what gets run, and a signature on each batch would not change that.
- **A log saved as the query.** Everyone's half-typed line would become the team's query, and each keystroke a version.

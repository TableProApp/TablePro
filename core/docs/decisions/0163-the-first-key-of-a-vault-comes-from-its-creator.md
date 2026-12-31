# 0163: The first key of a vault comes from its creator, and a device pins the newest certificate it meets

- **Status**: Accepted; amends 0056 and 0160
- **Date**: 2026-12-30

## Context

[0160](0160-a-vault-has-its-own-people-and-anyone-with-a-seat-can-make-one.md) lets anyone with a seat make a vault, and has the creator's device sign key version 1 and wrap it to the team owner. It left open:

- **How the certificates get there.** A wrap needs the recipient's `key.member` in the vault, and only the recipient writes it ([0056](0056-end-to-end-keys-per-account-and-device.md), Teams). A new vault has none of the owner's.
- **Who may write version 1, and for how long.** The creator can leave, lose their computer or go back to a backup before the key is up.
- **What a device makes of an old reset.** It pinned the first certificate that arrived. The owner's older one comes first, so someone who once reset their keys showed as "keys changed" to a person who had never met them.

## Decision

### Certificates in a vault

- **The server copies them.** In the transaction that makes a vault or adds a person, it writes each stored `key.account` of the person there as their `key.member`, in `av` order. A certificate names no scope, so the copy says the same in any vault.
- **They have no writer.** The person's own copy later is the same object and gets `applied`.
- **It leaves out the newest one when that may be the first of the two changes after a restore** (0051, Account keys after a restore): its `av` is above 1, and the one before it is missing or was written in another epoch. The app holds such a one back too, and brings it once it may.
- **A new team owner's certificates** are copied the same way into each vault they weren't in. Into the first vault their own app brings them.

### Who writes version 1

This is for every vault but a team's first. There the team's owner writes version 1, as before.

- **Only the creator,** while they are an Admin of the vault, or its Owner when the owner made it. Anyone else gets `role`, the Owner too.
- **The Owner, once the creator can't:** the account is gone, isn't in the vault, or is no longer an Admin. A creator who only lost their seat is not gone.
- **Never once the vault stored a version.** After that only a restart starts a key over (0056, No holder left).
- **The creator's set carries a wrap to the Owner** when the Owner has account keys. Without the wrap, or while the vault lacks the Owner's certificate at their current `av`, the answer is `key_dependency`. The creator's device waits and sends the set again.

What the server answers to a version 1:

| The vault holds | Answer |
|---|---|
| Another version 1 | `create_only` |
| The same version 1 and the rest of the set | `applied`, with nothing written |
| The same version 1, and the set has a new object | `change_set`, with nothing written. A new wrap gets `bad_statement`, or `create_only` when another wrap to that person is stored |
| No version, and the caller may not write it | `role` |
| A later version but no version 1 | `bad_statement` |

The rest of a refused set is `change_set`.

### What the app does

- **A device starts a key only for a vault it asked for itself.** It remembers the request across a restart of the app. A vault that shows no key is not enough, or a server could show an existing vault as empty and have it forked.
- **The Owner's device does it for someone else's vault only when the person asks there,** and never when it holds a version of that vault.
- **On `role` or `create_only` it drops the request** and waits to be confirmed like anyone else.
- **On `change_set` for a version 1 it already sees stored,** it sends the new wraps alone. The version wasn't refused, so it drops nothing.
- **Before the wrap to the owner,** the owner's newest certificate verifies, no alert is open, and this account compared the owner's words. The core refuses without them.
- **Nothing about vaults shows until the server offers it.**

### After a restore

- **The push-back of a version 1 goes up under the same rule** (0051, After a restore). Any device of the creator's account that holds it sends it, with or without a request of its own. The server doesn't ask for the wrap to the Owner in a vault made before the current epoch, since the Owner may have got keys later.
- **The creator can't write any more, and the Owner wrote another version 1 first:** the push-back gets `create_only`, and the vault ends on the devices that held the old one.
- **A backup from before the vault loses it.** Its scope answers `not_found`.

### A vault that never got a key

- **Its creator, while still an Admin, or its Owner can delete it with no step-up,** as nothing in it can be lost.
- **Only one made in the current epoch.** After a restore, devices may still hold the key and items of a vault that shows none. Then only the Owner deletes it, with a step-up, as any vault (0160).
- **The server looks again under its lock.** If a key arrived meanwhile, the creator gets `vault_role_required`, and the Owner `step_up_required` unless their last step-up is under 5 minutes old. So the app shows the Owner the usual warning whenever its last read says the vault has a key.

### People and the end of the plan

- **Someone added needs a seat in the team.** Someone who loses it keeps their place, and their role can still be changed.
- **A role in the first vault is always the role in the team.** The server refuses another one (`first_vault`), so the app sends the role the person has in the team when it adds them back.
- **The Owner can't leave, be taken out or get another role** (`vault_owner_fixed`).
- **Every change of a vault needs a DPoP proof from an approved device,** except leaving it with an account that has no keys.
- **After the plan ends,** leaving a vault, taking someone out and deleting it go on. Making one, renaming it, adding someone and changing a role stop.

### First use pins the newest certificate held

- **At first use a device pins the newest of the account's certificates it has:** those the scope already holds and those that arrive one after the other. It takes them in `av` order, each checked by its own signature.
- **Each identity key before the newest goes on the replaced list,** at the `av` of the certificate that took its place, endorsed or not. So what the person signed before a reset still verifies, and that key never comes back. A certificate under a key already on the list ends the walk.
- **It raises no notice and no alert.** The change came before the two met.
- **It moves no pin that exists.** A pin the person compared, or any other, takes an older, a newer or an unrelated certificate only as 0056 says (Pins).
- **What a server can do at first use.** It could always show only the certificate it wants pinned, and only the six words tell. Now it can also show a key of its own as Ana's at `av` 1 and her real one at `av` 2. The device pins the real one and lists the other as replaced, with no alert.
  - What the server's key signed at `av` 1 then verifies as history. That is enough to sign the version and the wrap a new device joins on.
  - A server can do that without this rule too, under an account it makes up, since joining checks neither the roster nor the creator (0056, Teams, Joining). New is only that the version carries Ana's name.
  - So once joining checks a vault's creator, it refuses a signer whose key reaches the pin only through a step nobody endorsed. That check comes with the creator's first key.
- **Not covered:** a page that ends between two certificates of a person can still raise the alert.

### A new device gets the 16 newest replaced keys of a person

- **The trust wrap carries at most 16 replaced identity keys of each pin,** those with the highest `av`. A server can make up as many as it likes for one person. Without an end the wrap passes the record limit, and every approval fails with `too_large`.
- **16 leaves room.** 500 people with full lists and 1,000 scope keys fit in one record, at the highest numbers an `av` can have.
- **A wrap that is still too large gives up more,** each step only when the one before wasn't enough:
  1. pins of first use with no alert and no replaced key, of people who left, from the end;
  2. half of the 16 replaced keys, and half again, down to none;
  3. every other pin of people who left that has no alert and no comparison;
  4. pins of first use with no alert and no replaced key, of anyone else.
- **Who left:** whoever is on no roster of the person's teams and vaults, and vouches for nothing in the next point. Rosters live only as long as the app runs, so while one is unread nobody counts as gone. A team the person left keeps its keys here and has no roster any more, so it isn't waited for.
- **Whoever a held version rests on never goes:** its signer, its holders, whoever they wrapped it to, and members not yet proven. A new device takes the version on its signer's word. Without that pin it would take it from whoever the server put in the signer's place, and show no alert. Records and wraps the server only placed there, and no holder signed, name nobody: it could fill the wrap with them. Objects of a newer suite wait in a table of their own and name nobody either. When a version came with an approval and its record hasn't, its signer is unknown, and nobody's pin goes.
- **An alert or a comparison never goes.** If what has to stay is too large, the approval fails with `too_large`, as before. The server writes the rosters, so it could otherwise hide someone, make up accounts until the wrap is full, and get the alert dropped.
- **Only the wrap is cut.** The approving device keeps its whole list.
- **What the new device loses with an older one:** it refuses what that key signed, instead of taking it as history. If the key ever comes back, that is a change like any other: followed when the pinned key endorsed it, an alert when not. Neither trusts more than at first use.

### A comparison is of one identity key

- **An endorsed replace keeps it.** The key the person compared signed the new one. A teammate's pin that was `compared` stays so; any other becomes `replaced`, as before.
- **An unendorsed change doesn't.** A comparison counts only with no alert open, and accepting the change says anew how the person did it.
- **Words read aloud count too,** in a call that names the identity key that was shown.
- **The file and the trust wrap keep their format.** Apps through 0.94.0-beta.2 already write `compared` beside replaced keys. One of them that follows a later replace writes `replaced`, so the person compares again.

### Words that don't match

- **The app writes it down.** Until 0.94.0-beta.2 the answer was only a message, and the next click on Confirm gave that key the team's key.
- **The pin gets its alert, and counts as not compared.** Nothing is wrapped to the account, and what it signs waits, as after a key change.
- **It ends** when a later comparison of the pinned key matches, by words or by code, or when the person takes other keys that the server offers. A pinned key that was replaced since never counts as compared again.
- **An endorsed replace doesn't end it.** Whoever holds the key the person turned down can sign the next one.
- **Both answers name the key that was shown.** One the device no longer pins is refused. Confirm sends that key first, so one that changed while the words were on screen is refused. After that, Confirm still follows a replace the compared key endorsed, as anywhere else.
- **A code of someone else is no answer.** This account's own code, or one of another person the device pinned, records nothing, and the app says whose it is. The app then doesn't confirm the person until a code matches or the person starts over. A fingerprint covers its account, so a server can't pass one account's code off as another's. It can still list one person as two accounts: a made-up one under their name, and their real one under another. Then the code on their own screen reads as someone else's, so the app says to answer that the words don't match.
- **A held restart can be turned down too.** It stays held, and its signer's words are compared again right there. Its own answer says that they didn't match, since the signer may be on no roster.
- **The row says that words or keys didn't match on one of the person's devices,** not "keys changed". It shows that when the pin has an alert, isn't retired, and no other key is on offer. An approval's merge can leave the same pin when the two devices pinned different keys, so the row claims no more than both cases share.
- **It counts in every team the two share,** since the pin is the account's. The person keeps the key of a team they already hold, until that key changes.
- **It binds only the devices that know.** One that is approved already doesn't, and can still confirm the person. So can every other owner and admin. A synced record would need a new kind and a merge rule, and the server could hold it back.
- **An approval passes it on,** also when a device is approved again. A later match is then repeated on each device that got it.
- **Recovery forgets it.** A device set up with the Recovery Key starts with no pins, so the person is met for the first time again.
- **A server can keep a match from ending it.** It makes up a key with a higher `av`, signed by itself, and the person has to answer that first. It could do the same to any alert before.
- **A key offered later raises no notice,** since the alert is open already. The row then says that the keys changed.
- **An approval needs none of this.** Words that differ end the request there, and the next request has new words.

## Older apps

- **The file keeps its format.** 0.93.0, 0.93.1, 0.94.0-beta.1 and beta.2 open one with such a pin and refuse to confirm the person. Their row says "Keys changed", and their sheet that the change was already settled. Only a newer app, or other keys, ends it.
- **0.93** doesn't read the library of a second vault and rotates none of its keys.
- **0.94.0-beta.1 and beta.2** show a second vault as another team, with no name. They can offer to set up its key, and the server refuses unless the rule above allows it. They can show "keys changed" for a teammate who once reset.

## What this changes in earlier records

| Where | Change |
|---|---|
| 0056, Pins, First use | The newest certificate held, not the first to arrive |
| 0056, Pins, Replace | A compared pin stays compared |
| 0056, Pins | A trust wrap carries at most 16 replaced identity keys of each pin, and leaves out more, but no signer or holder of a held version, when it's too large |
| 0056, Pins, Any other change | Words that don't match open the alert too |
| 0056, Teams | Version 1 comes from the vault's creator, and the server writes certificates into a vault |
| 0160, Making a vault | The rules for version 1, and what happens when it is refused |
| 0160, People and roles | The first vault's roles are always the team's, and what goes on after the plan ends |
| 0160, Leaving and deleting | A vault that never got a key can be deleted by its creator |

## Alternatives considered

- **Each person's own device writes their certificate into a new vault.** The creator would wait for the owner to open their computer, and couldn't share anything until then.
- **Any Admin may write version 1.** Two people would race, and a server could pick whose key everyone gets.
- **The Owner may always write it.** The Owner's older app would offer it and take the key over while the creator is still asking for the words.
- **Keep the pin at the first certificate and hide the alert.** The pin would then name a key the person no longer has, and nothing could be wrapped to them.

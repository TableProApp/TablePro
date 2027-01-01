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
- **A new team owner's certificates** are copied the same way into each vault they weren't in.
- **A key change is copied too.** When someone rotates, recovers, resets or replaces the recovery key, the server writes the new certificate into every vault they are in, the first one too, in the same transaction. When they leave or are taken out, it first copies the ones the vault still misses. The one held back after a restore stays out here too. Their own app brings the same objects and gets `applied`.

### Who writes version 1

This is for every vault but a team's first. There the team's owner writes version 1, as before.

- **Only the creator,** while they are an Admin of the vault, or its Owner when the owner made it. Anyone else gets `role`, the Owner too.
- **The Owner, once the creator can't:** the account is gone, isn't in the vault, or is no longer an Admin. A creator who only lost their seat is not gone.
- **Never once the vault stored a version.** After that only a restart starts a key over (0056, No holder left).
- **The creator's set carries a wrap to the Owner** when the Owner has account keys. Without the wrap, or while the vault lacks the Owner's certificate at their current `av`, the answer is `key_dependency`. The creator's device waits and sends the set again. When it already knows the Owner has keys, it sends nothing before the certificate is there. Only for an Owner who never had keys does it start the key alone.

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
- **On `role` or `create_only` it drops the request** and waits to be confirmed like anyone else. It drops it too when the vault is gone from the scopes it was in.
- **On `change_set` for a version 1 it already sees stored,** it sends the new wraps alone. The version wasn't refused, so it drops nothing.
- **Before the wrap to the owner,** the owner's newest certificate verifies, no alert is open, and this account compared the owner's words under the name the app shows (0160). The core refuses without them.
- **Nothing about vaults shows until the server offers it.**

### Whose key a new device takes

This is for every vault but a team's first, where 0056 stays as it is.

- **The version has to go back to the vault's creator or its Owner.** One of them signed it, or signed an earlier version, and from there each next one is signed by someone who held the one before. The wrap to this account comes from a holder too. Anything else is refused with `keys.not_holder`.
- **Only under the key pinned for them now.** A key on the replaced list signs history, and founds no vault, even when the step after it is endorsed. A replace certificate doesn't name the key it replaces: only the old key signs that step, and the new key's own signature leaves it out. So a server can put its own key before Ana's real one and add an endorsement that verifies.
- **Any version founds, not only the first.** One the creator or the Owner signs with a new key is as good as version 1.
- **A creator counts while they are an Admin of the vault,** or its Owner. When the account is gone, is out of the vault, has another role, or the answer leaves them out, only the Owner's version counts.
- **This account counts for its own devices,** as nobody else has its key.
- **The Owner can take it from someone they compared** (below).
- **The creator is the server's word** (`GET /v2/sync/teams/{team}/vaults`), and so is the Owner. No signature of a person covers either.
  - The server can name anyone. It still needs a version signed by the key this device pinned for that person, and it can't make one.
  - It can name someone who works with it, or an account it made up. Then a new device takes that person's key. This check doesn't stop that. The server can show that account to the new device alone, so nobody else sees it among the vault's people. The two then hold different keys, which only shows once their items don't open for each other.
  - Someone who held the key once and works with the server can sign the next version on top of a founder's. The way back to the founder is then real, and a new device takes it. 0056 has the same limit: a holder's signature counts, and only the server says who left.
- **What a scope is comes from the server too.** A scope once listed as a vault of a team stays one on that device, whatever a later answer leaves out. When an answer names another team, it is a vault of that one.
  - Until a scopes answer listed the scope, the device doesn't know what it is, and joins nothing there. The row says `Reading`. That is so before the first pass of a new install, after an update from an older app, and for a scope that isn't listed any more.
  - A scope listed with no team counts as a first vault. Otherwise nobody could join a team on a server that knows no vaults. So a device that never saw the scope as a vault still joins it under 0056's rule when the server leaves the team out. The app looks the same to the person as with a first vault.
- **It is asked in each pass while the device holds no version of the vault,** and once after a start of the app for the vault's row.
  - A failed call isn't an answer, nor is a list that leaves this vault out or names a creator the app can't read. The device waits and asks in the next pass. One entry it can't read doesn't keep the other vaults waiting. A vault without a creator is an answer.
  - The key objects a pass brings are kept first and judged on the answer after them. The people and their roles are those of the pass's start. Someone who left between the two still counts in that pass.
  - A pass that pulls the vault more than once asks after each pull, so each decision rests on one answer, the last. An answer read before the key came is never used for it, also when the pull was cut off before the next answer: settling an alert or an approval then takes no key, and the row says `Reading`.
  - A vault that isn't listed any more is joined on no answer from before.
  - Once the device holds a version, an earlier answer stands in for a failed call. It then decides only what the row says and whether a founder's app changes the key.
- **A device that holds a version follows 0056** (Verifying and advancing). Who made the vault changes nothing for it.
- **An approval passes a version on without this check** (0056, Device approval). The approving device took it under the rule, or in an app from before it.
- **A version an older app took is never checked.** 0.94.0-beta.1 and beta.2 join a second vault under 0056's rule. 0.93 doesn't get that far: the server lists it no second vault. The newer app keeps such a version, and its row says when someone new couldn't check it.
  - It doesn't check it once on the update. A creator who left since looks the same as one the server made up, so the check would take a good key from people who use it.
  - A founder's app that holds the same version changes the key and ends it. When it holds another one, the two devices are on two keys, and the version records don't agree. 0056 raises the conflict for that.

### The founders' apps change a key nobody new can check

Replacing a recovery key is ordinary, and so is leaving. Neither should make the next person wait for someone to act.

- **When:** the vault's key goes back to no version that its creator or its Owner signed with the newest key they have. The founder replaced their key, left, or has another role.
- **An open alert is not one of these.** A founder whose words didn't match, or who has a key this person hasn't accepted, still has the version they signed. A rotation would leave them out of it, after one wrong answer. The app waits for the person, and the row says `SettleAlert`.
  - When the words never match, an Owner or Admin takes that person out, and the next pass changes the key.
  - The Owner can't be taken out. They replace their recovery key, and this person compares the new words. When those don't match either, the server shows this person another key as the Owner's, and nothing in this vault is safe to add.
- **Who:** the app of the Owner, or of the creator while they are an Admin, in its next sync, if it holds the key. It is the rotation of a `rotation_due` vault (0056, Teams), with the same back-off, and the same recipients less those left out below. Someone confirmed meanwhile gets a wrap of the new version.
- **It waits for nobody, and leaves out whoever only a lost computer may have let in.** 0056 leaves a rotation to a member who removed a computer or recovered, since their app asks whom to leave out. Here a recovered member's new device refuses the version too, so theirs never comes.
  - **Who stays:** this account, whoever started the key, whoever signed a version and was compared here, and everyone they let in, directly or through others who stay. A signature counts while its account hasn't removed a computer or recovered since. The Owner is no exception.
  - **The comparison counts for the key that was compared,** with no open alert. A version signed under a key it replaced doesn't count that way, since a server can make up what came before a key. Removing a computer or recovering leaves that key as it was, so the signer stays, and whoever they let in before does not.
  - **A reset doesn't count as removing a computer or recovering,** as in 0056, where it leaves the rotation to any holder. A creator's reset would otherwise empty most vaults. The cost: when an Admin loses every computer and the recovery key, whoever the thief confirmed before the reset stays until someone takes them out.
  - **What lets someone in:** a wrap to them by anyone but the version's signer, or by the signer when the version starts the key over or they didn't have the one below. A rotation passes the key on to whoever had it, so it vouches for nobody. Neither does a copy to one's own new keys.
  - **A member who changed the key with their new keys** was asked about the people they had let in (0108), so those they kept stay.
    - An Admin who still owes a rotation changes the key once more after the Owner's app did. Nobody left out comes back with it.
  - **Being taken out ends it.** Whoever was added again needs someone who vouches for them since.
  - **When a version below is missing,** its signer's wraps don't count, as they may only have passed the key on. Without version 1, only those this account let in stay, and those they let in. The app doesn't wait for the missing one, or a server could hide a record and block the change for good.
  - **Whoever is left out stays in the vault** and waits to be confirmed again. No key goes to anyone new.
  - **A server can still hide one wrap of the version below.** The signer's wrap to that person then looks like letting them in, and they stay. They have the version in force already, and today they'd get the next one too.
  - **A server can hide a person's newer certificate from the Owner's app.** The app then wraps the new key to the account keys it knows, which a computer that person removed may still open. That isn't new: [the threat model](../security/sync-threat-model.md) has it for every team key.
    - It also still counts what that person signed before, so whoever the lost computer let in stays. They have the version in force already. The row says `Held`, and nothing tells the Owner.
    - An honest server leaves this gap only for the certificate held back after a restore, when the person goes before their next key change. It copies any other within the recovery itself, or at the latest as the person leaves or is taken out (Certificates in a vault). One from before those copies waits for the person's own app, and the certificate never comes when they go before it syncs.
- **Once.** The new version carries the founder's own newest key, so nothing is left to change, however many people are added. When two apps go at the same time, the server takes one, and the other reads it and stops.
- **The server's rules allow it already:** an Owner or Admin who holds the version in force writes the next one, marked or not.
- **It isn't a new way to keep apps busy.** One of these rotations needs a founder's key change that the person accepted, a founder who left or got another role, or a server that lies about who the founders are and hides versions from their devices. Such a server can set `rotation_due` after each rotation today, and gets as many rotations. Here it can also get people left out, by hiding the records that show who let them in. They wait to be confirmed again, and nobody gets a key by it.
- **An Admin's app does it too when nobody in the vault signed the key,** nor a version it follows from. That leaves the Owner someone to compare. It is once as well: from then on the Admin is who signed.
- **It waits** while a member may hold the key without a proof this device can check (0108), since a rotation would leave them out.
- **An older app doesn't do it.** The row then waits until that person updates.

### What a vault's row says

The core answers one of these for each vault but the first (`vault_key`), and the apps show it. They make up no state of their own.

| State | What it means | Who ends it |
|---|---|---|
| `Reading` | The people, the creator or the key objects aren't read yet | The next pass |
| `NoKey { by }` | No key yet | `by`: this person starts it, or the one it names does |
| `Starting { Pass }` | This device was asked, knows it may start the key, and sends it | The next pass |
| `Starting { CompareOwner }` | The key would go to a key nobody compared | This person compares the Owner's words |
| `Starting { OwnerKeysChanged }` | The Owner's key changed | This person compares the new words |
| `Starting { OwnerWordsDiffer }` | The Owner's words or keys didn't match on one of this person's devices | This person compares them again |
| `Starting { OwnerKeys }` | This device knows the Owner has keys, and the vault lacks their certificate | The server, or the Owner's app |
| `Starting { OwnerUnknown }` | The list has no Owner, or the app showed one with no name and email (0160) | This person presses Create Key once the Owner's name shows |
| `Unconfirmed { ends }` | There is a key, and none of it is for the keys this account has now. A wrap to a key from before a reset doesn't count, nor does one of an older version this device can't check when a newer version left this account out | As `ends` says |
| `KeysChanged { person }` | The key hangs on a person whose key changed. Also when this device has a version and that person signed the next one, or let in whoever did. When they did that before a reset, accepting the change stops the vault here, and an Owner or Admin changes the key | This person accepts the change |
| `WordsDiffer { person }` | The key hangs on a person whose words or keys didn't match on one of this person's devices | This person compares them again |
| `Refused { ends }` | The key goes back to nobody this device can check | As `ends` says |
| `Held` | This device has the key, and knows of nothing that would keep someone new out | |
| `Held { newcomers_wait }` | This device has it, and someone new may be refused | As `newcomers_wait` says |
| `Stopped` | This device's key of the vault stopped or ended | The team's row says why (0056) |

A device that has a version and an open alert on whoever signed the next one, or on someone who confirmed them on the way, stays on the version it has (0056). It sends nothing under that one, also to a server that would take it, so a change stays on the device and goes up, under the new version, once the alert is settled. Until then it can't read what the others write. The row names the person, since nothing else ends that, and `access` says `compare_words`. The app leads to comparing their words and never offers to accept the key without: a server can make up a key, and it signs validly. A next version its signer didn't sign changes nothing in the row, since the person would only stop the device by settling the alert for it.

What comes next, as far as this device can tell. It reads who holds the key. It can't read what another device still has to ask its own person.

| End | When | Who does what |
|---|---|---|
| `Opens { people }` | The Owner was given the key, or the creator used it | The app of one of them changes it in a later pass, or asks its person first |
| `SettleAlert { person }` | The key hangs on someone this person has an open alert on | This person accepts their new key, compares again, or has them taken out |
| `ConfirmFirst { people }` | This device would change the key, and these may have it without a proof (0108) | This person confirms them |
| `OwnerSetsUpKeys { owner, by }` | The Owner has no keys, and no creator has the vault's key | The Owner sets up their keys, and one of `by` confirms them |
| `Confirm { person, by }` | `person` has keys and not the vault's | One of `by`, who have it, confirms them |
| `MakeAdmin { people, otherwise }` | Those who have the key may neither confirm nor sign the next one | The Owner makes one of `people` an Admin |
| `Compare { with }` | The Owner's device refuses the key, and `with` signed it | The Owner compares words with `with` |
| `HolderSigns { people, otherwise }` | Nobody in the vault signed the key | Nobody yet. The app of one of `people` signs the next version in a later pass. When it names this account alone, that is their app on another computer |
| `AddBack { person }` | Nobody in the vault has the key | The Owner adds `person` back as an Admin, or deletes the vault when that account is gone |
| `KeyLost` | Nobody is known who still has it, as when its creator reset their keys | The Owner deletes the vault |

- **`by` and `people` name everyone who may have the newest version** under the key they have now: whoever signed it, wrapped it or was given it. Whoever used the key comes first. Someone who reset their keys has nothing, and adding them back brings nothing.
  - A wrap still counts here when the person who signed it replaced or reset their keys since: the app that took it kept what it opened. For a decision on a key such a wrap counts as 0056 says, and this list decides on none.
  - While an alert is open, the new key it offers counts too.
- **Being given the key isn't having it.** Whoever got a wrap may have an app that refuses it, and no other device can tell. Only a version or a wrap they signed shows that their app took it.
  - So the Owner's device never waits for a creator who only got the key: both could refuse it, and each would wait for the other.
  - A creator who signed nothing with the key they have now isn't in `Opens`.
  - Having used the key once isn't having it now either: an app on a new computer reads the vault anew and may refuse what the old one took.
- **`otherwise` says what the Owner does when nothing comes of `people`.** The app names the people first, and this second.

  | Value | When | What the Owner does |
  |---|---|---|
  | `AddBack { person }` | Someone out of the vault may have the key. Whoever signed it comes first, then whoever used it | Adds `person` back as an Admin |
  | `DeleteOnceRefused` | Nobody else may have it, and one of `people` or this account used it | Deletes the vault once their apps refused the key too |
  | `Delete` | Nobody else may have it, and nobody saw `people` use it | Deletes the vault if their apps refuse the key, and this account's other computers too |

- **`KeyLost` comes only when no wrap and no use of the newest version names anyone** who could still have it. This account counts too when it was given the key, since another of its computers may have taken it. In doubt the row names the people first and deleting second.
- **`Compare` and `HolderSigns` mostly show on the Owner's device.** The others read `Opens` with the Owner's name while the Owner has a wrap, since they can't tell that the Owner's app refuses the key. The Owner's own row then says how it goes on.
- **A test holds the table to its word.** It takes honest people through random orders of signing, confirming, comparing, words that differ, resets, new recovery keys, new and second computers, leaving and syncing, then has everyone do what their row says. It ends when everybody in the vault has the same version with a key someone new can check, or when deleting is all that is left.
  - After every step it checks that each key held goes back to a founder or to someone the Owner compared, that a newer one goes back there or follows from the one held, that nobody holds one unconfirmed or gets a newer one after they were taken out, and that no row calls a key lost that someone could still have.

### The Owner takes a key from someone they compared

A creator can leave, or reset their keys, before the Owner's app ever read the key. The Owner then has a wrap of a key from someone who counts no more, and it may be that no founder's app holds it. Without a way out, the vault could only be deleted.

- **Only the Owner,** and only while their app refuses the key otherwise. Their app then changes the key, so nobody else has to compare. A creator who was given the key doesn't stop it, since their app may refuse it as well.
- **Whom:** one of the vault's people now, who signed the newest version or one it follows from, under the key pinned for them, with no alert open. The words prove whose key signed it, which is more than the server's word for who made the vault.
- **An older comparison counts.** When the Owner compared that person before, in any team, their app takes the key with no new question, also while the creator is there. The Owner then trusts that person not to work with the server, as everywhere they confirmed them. It counts for the identity key they compared, and for no other.
- **That they are in the vault now is the server's word.** Someone compared once and taken out since can be listed again by a server that lies. The Owner's app then takes a key they signed with no question.
- **At first use the server can show an older version** and hold back the newer ones. The app takes what it was shown, and goes on once the newer ones come (0056).
- **Someone who only received the key** signed nothing to compare. Their app signs the next version first: any holder's when the vault is `rotation_due`, as it is after someone left, and an Admin's in any case. A holder who isn't an Admin and finds no mark can't, so the Owner makes one of them an Admin.
- **An Owner with no keys** sets them up first. Nothing of the vault can be wrapped to them before that. Then an Admin confirms them, and they compare as above.
- **Nobody in the vault has the key:** the Owner adds someone who has it back, as an Admin, and compares words with them if they signed it. When that account is gone, or reset its keys, deleting the vault is the only way.

### What the device remembers

- **State format 8 adds `vault_requests`:** the vault this device was asked to start a key for, and the epoch it was in. It is a new table in the standard shape, so the oldest reader stays what it was (0105).
- **A request of another epoch starts nothing.** After a restore, another device may hold a key the server lost.
- **Back in an older app the request is gone.** 0.93.1 and later open the file, sum the table with the rest and leave it alone. Their first write makes the file their own format, and the next newer build clears the table. The vault still has no key then, and the row says `NoKey`. The creator asks again, or the Owner starts it when they may. Nothing is taken for started, so nothing forks.
- **Which team a scope belongs to is gone then too.** Until a pass reads the scopes again, the device joins no team it holds no version of, since it may be a vault. This holds for the first start after an update from 0.94.0-beta.1 and earlier as well. A server that leaves the team out in that answer gets the first vault's rule there.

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
- **No vault's first key starts after the plan ends,** though the server takes key objects then. One asked for before stays asked for, and starts once the plan is back. Words can still be compared meanwhile.

### First use pins the newest certificate held

- **At first use a device pins the newest of the account's certificates it has:** those the scope already holds and those that arrive one after the other. It takes them in `av` order, each checked by its own signature.
- **Each identity key before the newest goes on the replaced list,** at the `av` of the certificate that took its place, endorsed or not. So what the person signed before a reset still verifies, and that key never comes back. A certificate under a key already on the list ends the walk.
- **It raises no notice and no alert.** The change came before the two met.
- **It moves no pin that exists.** A pin the person compared, or any other, takes an older, a newer or an unrelated certificate only as 0056 says (Pins).
- **What a server can do at first use.** It could always show only the certificate it wants pinned, and only the six words tell. Now it can also show a key of its own as Ana's at `av` 1 and her real one at `av` 2. The device pins the real one and lists the other as replaced, with no alert.
  - What the server's key signed at `av` 1 then verifies as history. That is enough to sign the version and the wrap a new device joins on.
  - In a team's first vault a server can do that without this rule too, under an account it makes up, since joining checks neither the roster nor the creator there (0056, Teams, Joining). New is only that the version carries Ana's name.
  - In any other vault a key from before the pinned one founds nothing (Whose key a new device takes).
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
- **A made-up key can hold a team's changes back, also after the server is put right.** It is a new key for a teammate this device pinned, and a restart signed by it. The device sends nothing under the team's key until the person answers, and it keeps what it got. No answer turns the offered key down: accepting it is all that ends the wait, and that is the wrong one here. No secret leaks, and a server can refuse every change anyway. An answer that drops the offered key is [#5891](https://github.com/TableProApp/TablePro/issues/5891).
- **A key offered later raises no notice,** since the alert is open already. The row then says that the keys changed.
- **An approval needs none of this.** Words that differ end the request there, and the next request has new words.

## Older apps

- **The file keeps its format.** 0.93.0, 0.93.1, 0.94.0-beta.1 and beta.2 open one with such a pin and refuse to confirm the person. Their row says "Keys changed", and their sheet that the change was already settled. Only a newer app, or other keys, ends it.
- **0.93** doesn't read the library of a second vault and rotates none of its keys. It opens a state file of format 8 and keeps working.
- **0.94.0-beta.1 and beta.2** show a second vault as another team, with no name. They can offer to set up its key, and the server refuses unless the rule above allows it. They can show "keys changed" for a teammate who once reset.

## What this changes in earlier records

| Where | Change |
|---|---|
| 0056, Pins, First use | The newest certificate held, not the first to arrive |
| 0056, Pins, Replace | A compared pin stays compared |
| 0056, Pins | A trust wrap carries at most 16 replaced identity keys of each pin, and leaves out more, but no signer or holder of a held version, when it's too large |
| 0056, Pins, Any other change | Words that don't match open the alert too |
| 0056, Teams | Version 1 comes from the vault's creator, and the server writes certificates into a vault |
| 0056, Teams, Joining | In a vault but the first, the version joined at goes back to the creator or the Owner |
| 0105, Formats | Format 8 adds `vault_requests` |
| 0160, Making a vault | The rules for version 1, and what happens when it is refused |
| 0160, People and roles | The first vault's roles are always the team's, and what goes on after the plan ends |
| 0160, Leaving and deleting | A vault that never got a key can be deleted by its creator |

## Alternatives considered

- **Each person's own device writes their certificate into a new vault.** The creator would wait for the owner to open their computer, and couldn't share anything until then.
- **Any Admin may write version 1.** Two people would race, and a server could pick whose key everyone gets.
- **The Owner may always write it.** The Owner's older app would offer it and take the key over while the creator is still asking for the words.
- **Take a founder's older key when every step to the pinned one is endorsed.** A server can add such a step in front of a real one, as above.
- **Have the creator sign who made the vault.** The server would still pick which creator it names, and what counts is whose key signed version 1, which is signed already.
- **Keep the pin at the first certificate and hide the alert.** The pin would then name a key the person no longer has, and nothing could be wrapped to them.

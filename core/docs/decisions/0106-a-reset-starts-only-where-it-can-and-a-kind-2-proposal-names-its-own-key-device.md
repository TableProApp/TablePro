# 0106: A reset starts only where it can, and a kind 2 proposal names its own key device

- **Status**: Accepted; amends 0051, 0056 and 0065
- **Date**: 2026-11-29

## Context

Review R1 of the key flows found six faults in the reset of [0056](0056-end-to-end-keys-per-account-and-device.md), Reset, and its wire rules in [0051](0051-sync-protocol-and-record-rules.md), Resets.

- A reset that keeps the scope keys (kind 2) never got past the real server. The device drew new device keys for its proposal and proved the push with their DSK. The server takes kind 2 only from an approved device, which it reads from the row: the proof's key must be the DSK of the key device the row holds, certified at the current `av`. A new DSK is no row's, so every kind 2 proposal was `bad_statement`. The fake server took it, and the server's own vector proposed under the row's key device, so neither test saw it.
- A kind 3 reset that a server restore lost raised its notice and then swallowed the server's `step_up_required`, so the app's Confirm It's You got a success and never stepped up.
- The Mac offered Reset and Start Empty on every lock, while the core refused it on most with `bad_statement`, which the app words as the server's refusal. Nothing said that a new sign-in is the way.
- After an activation, the first team that refused the new `key.member`, as one the account had no seat in, stopped every team after it, and Finish reported a reset that had finished as failed.
- A team's only owner or admin who reset while an editor held the team key had no way back in the app: the editor may not confirm it, and the owner may not restart while a member holds the key.
- A kind 3 proposer holds no pin, so the check that a rotation took its reset's `av` never passed. The reset stayed pending after the server ended it, and Finish failed on the proposal the tombstone had removed.

## Decision

- **Kind 2 proposes under this device's own key device.** The proposal's `key_device` and device certificate name the key device and keys this device holds, certified at the current `av`, under the new ASK, and its proof and the activation's are that DSK. That is the only proposal 0051's two checks both take: the row's standing and the DSK the proposal names. The activation keeps those device keys. Kind 3 still draws new device keys. The server's rules do not change.
- **Where a reset starts.** Kind 2 starts on an approved device. Kind 3 starts on a device that needs approval or that a rotation left out (`LeftOutOfRotation`). Any other lock refuses both kinds on the device as `sync.locked` with its cause, or as `sync.update_needed` when only an update clears it. A removed row, an account a restore ended, a file with no anchor and a stopped personal key need a new sign-in first, and the apps say so in place of the reset. A reset made on another device (`OwnAccountReset`) offers none, since that device approves this one. A wrong kind and a second pending reset are `sync.not_allowed`. None of these is a server refusal, so none is `sync.rejected`.
- **A lost kind 3 proposal asks its caller.** When a restore lost a pending kind 3 reset and the server asks for a step-up, `resume_reset` raises the notice of [0065](0065-the-restore-check-reads-the-wal-timeline-and-the-server-and-key-rulings-are-settled.md) once and returns `step_up_required` with the challenge. A pass logs it and goes on. The app's Confirm It's You steps up and calls again, and once the proposal is up the notice goes.
- **An activation reaches every team it can.** After the activation applies, the device copies its new certificate into each team in turn. A team that refuses it stops no other. `activate_reset` answers with the teams that wait and each one's code, and the reset reads as done. Later passes send the certificate to those teams again.
- **A reset warns a team's only confirmer.** Only an owner or admin confirms a member, and only while no member on the roster holds the current version may an owner restart the key (0056, Teams). So a team's only owner or admin who resets while another member holds the key has no one to confirm it again. The reset sheet names each such team, where this account is the only owner or admin and another member holds the current key, and asks the person to make another holder an admin first. It warns and never blocks: the reset is the way back for someone who lost every device. After the reset, the team's keys page says to make a holder an admin in the web portal, who then confirms this account. The core decides which teams these are (`TeamKeys::sole_confirmer`, `teams_only_this_account_confirms`), so every app shows the same ones.
- **A kind 3 proposer sees a rotation end its reset.** A device with no pin took its reset's `av` from the newest certificate its own IK signs. A certificate at the reset's `av` that the proposal's IK did not sign, and that its own IK signs, ends the reset as superseded, the way a certificate the pin's chain verifies ends it on a device with a pin.

## Consequences

- A kind 2 reset works against the real server. A device keeps its key device id through its own reset, while every other device joins again by approval with a new one, as 0056 says.
- The fake server now judges a reset proposal as the real one does: kind 2 from an approved row, kind 3 from one that is not, and a device certificate naming the proof's key.
- A server can end a kind 3 proposer's reset by serving a certificate at its `av`. It could refuse the activation anyway, so this gives it nothing new.
- A team that waits for the new certificate is sent it on every pass until it takes it, and a pass logs its refusal.
- Windows offers the same kinds per lock as the Mac and names the teams an activation left waiting.
- A team whose only owner or admin reset waits for a role change in the portal. The maintainer ruled this way on 2026-11-30 over the two protocol changes below.

## Alternatives considered

- **The server judges kind 2 by the row's standing alone.** The proof would then show only that the caller holds the new DSK, not the approved device's, so any holder of the row's tokens could propose a reset that keeps the scope keys.
- **Kind 2 carries both proofs.** A second signature by the approved DSK over the proposal would let the device take new keys, but it changes the wire format, and a reset gives no reason to replace the keys of the one device it keeps.
- **Let any holder confirm an owner or admin who reset.** An editor could then hand the team key to an identity key that changed with no endorsement, which is the case the confirmation exists for.
- **Let an owner restart while only editors and members hold the key.** The restart has no ring, so every secret sealed before it is lost while members still hold the key that opens them.
- **Block such a reset.** It would strand a person who lost every device, for whom the reset is the only way back.
- **Swallow `step_up_required` and add a separate call for the app.** Two calls for one flow, where the existing one already carries the challenge to the app.

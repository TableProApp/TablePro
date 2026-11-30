# 0104: A move with no zone listing meets this device's own copy, and a stopped move back can be kept

- **Status**: Accepted; amends 0051, 0054, 0055 and 0073
- **Date**: 2026-11-29

## Context

- [0054](0054-one-sync-engine-in-the-core-for-tablepro-sync-and-icloud.md), When the last pass cannot run, has such a move meet the service "against this device's CloudKit bases alone". The engine merged against the move marker whenever the service copy carried one. A device whose last pass came before another device edited a record and moved then sent its older value as its own edit, over the moved one. A license without iCloud Sync, or a profile that forbids iCloud, sends every Mac down this path ([0073](0073-moves-the-account-choice-and-the-policy-gate-are-settled.md), Policies).
- A move back that stopped once its row was written rests personal data on TablePro Sync until the person moves again (0073, The move row). Choosing TablePro Sync on that service did nothing, and the Mac never read `open_move`, so personal sync stayed off while the Sync pane showed the service up to date.
- A second arrival that waited behind one that went through found a `Done` row, let go of the personal bases again and met the stores as a new arrival. A first upload's then took the server's copy over what the person edited between the two.
- The Mac took a profile that forces TablePro Sync on a Mac on iCloud as Off, so the move it asked for was a first upload: it deleted the iCloud state file, and the server's copy won over unsent iCloud edits. [0055](0055-managed-policies-for-the-sync-provider-and-tablepro-app-traffic.md) asks for the move off iCloud there.
- A move the core finished while the app kept the provider it left, after a restart cut it short or the app quit between the two, was never taken up by the Mac.

## Decision

### A move with no zone listing

- A move whose zone could not be listed, with no last pass, with iCloud forbidden, or after the zone went, cannot tell whether this device's CloudKit copy is older or newer than the one the first mover marked. A service copy whose marker names another copy than this device's CloudKit base meets the device against that base, in a three-way merge, so only what the device changed since its own copy goes up, and a content edit that came with the moved copy wins over a deletion made from an older one, as on iCloud.
- A marker that names this device's own copy, a device with no CloudKit base for the record, and a move that listed the zone after its last pass keep 0054's marker rule.
- Consequence: an edit another device sent to iCloud after the first mover's last pass, which this device pulled before it lost iCloud, reads as no edit of this device's. Its newer value stays behind unless the device that made it moves with it.

### Staying on TablePro Sync over a move back

- `choose_provider(TablePro Sync)` on a service opened for TablePro Sync whose file holds an open move back ends it: the row goes, under the policy gate as a move commit, and personal sync is on again. What the move back already deleted on iCloud stays deleted there, since the person confirmed each of those, and the iCloud file is left as the move left it. A finished move back is the app's to take up, and with no move back it changes nothing.
- A move back that finishes drops the service file's personal rows, key objects aside, in the commit that marks it done: what the file agreed says nothing of the stores iCloud fills from then on.

### TablePro Sync again after Off

- The maintainer's ruling. Off from TablePro Sync rests personal data and keeps the service file's personal bases. When TablePro Sync is chosen again and the file still holds them, with no move back recorded, no restore under it and no account choice waiting, the return is no first upload: nothing is let go, no kind is refilled, and the arrival goes on from those bases.
- In that arrival's pass, a record the server changed since its base merges three-way against it as a team record does: a field only one side changed takes that side's value, so an edit made while off stays and goes up, and a field both changed opens a conflict with each side's value, the server's in the store until the person picks Keep Mine or Keep Theirs. A settings option both changed opens one on its document. A deletion on either side meets an edit by 0051's personal rule, as any offline deletion does: only a field both sides changed asks. A record the server did not change goes up as an ordinary edit. Later passes merge personal records by 0051's personal rule again, except one with a conflict open, which stays contested whatever pass brings it until the person decides. A record this build could not read during the return is held, and merges by the personal rule once it can be read.
- With no bases kept, as on a device that never synced personal data here, or after a move back or a restore, the first upload stays as 0055 has it: the server's copy wins.
- The conflicts are listed and decided through `conflicts` and `resolve_conflict` as team ones are, and a record with one open waits to go up until it is decided, with the envelopes of the secrets it owns. The Mac lists them with or without Team Library, ends them at a sign-out, and its conflict sheet names this Mac and its other devices for a personal one.

### A second arrival

- An arrival that finds a `Done` row for TablePro Sync, read under the pass lock, returns at once with nothing done.

### The move back's CloudKit calls

- The move back's fetch and its deletions go in calls of at most 200 names, and a call CloudKit answers `limitExceeded` goes again in halves. The pass's fetches by name use the same calls.
- Each deletion call fetches its records again right before it, in one call over the same names, and leaves any whose content changed since the base or that this build cannot read, so CloudKit's window between a fetch and an unconditional deletion stays one round trip per call (0054, Back to iCloud), however many calls the move back takes. A call CloudKit finds too large goes again in halves, fetch and deletion together. Each call's deletions are committed before the next goes, so a move back that stops short asks again only for what is left.

### The Mac

- Under a profile that forces TablePro Sync, a Mac on iCloud with an iCloud state file keeps iCloud as its stored provider, stopped by the profile, until the person reviews the move from it. The move runs without the last pass (0055, `move_to_service_without_icloud`). A Mac on iCloud with no state file, which never synced with iCloud, and a Mac that is off, go or stay off until the person confirms the first upload.
- `open_move` runs on the core's runtime, as every call that reaches the state files does, so an app reads it from any thread (E2E W4: Windows panicked reading it off the runtime). It starts TablePro Sync's engine first, as any call that needs it does, so a move its file holds is not read as none while the engine waits to start. With no sign-in there is no move, and it answers none.
- The Mac reads `open_move` once for each service that opens, again after a move back that failed, after a read that failed, and on each status change while a move is open. A move that went through is taken up: the stored provider becomes its target, and TablePro Sync's first pass runs. A provider the person chose since launch stands instead, and a read such a choice overtook is dropped; across launches, a provider chosen over a move ends it in the core ([0086](0086-a-move-reads-the-zone-s-deletions-another-provider-ends-a-move-and-the-app-closes-sync.md)), so no row is left to take up. With no service open, the person's next choice of the target finds the move done and keeps it: an arrival after a finished one does nothing, and a move from iCloud that went through returns at once. An open move back shows at the top of the Sync pane with Resume Move, which opens the move-back sheet, and Cancel Move, which keeps TablePro Sync.

## Consequences

- No move with no zone listing sends a value the device only held from an older iCloud copy.
- A stopped move back is the person's to resume or cancel, after a restart too, and never stops personal sync silently.
- A move back of more records than one CloudKit operation takes goes through.
- TablePro Sync, Off and TablePro Sync again keeps what this device changed while off, and asks about each field both sides changed. A deletion made while off goes up too, as an offline one would.
- Choosing TablePro Sync from Off is still the first upload, on every platform.

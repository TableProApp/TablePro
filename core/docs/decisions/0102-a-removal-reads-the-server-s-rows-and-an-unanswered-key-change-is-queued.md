# 0102: A removal reads the server's rows, and an unanswered key change is queued

- **Status**: Accepted; amends 0056 and 0064
- **Date**: 2026-11-29

## Context

A review of the key flows ([0056](0056-end-to-end-keys-per-account-and-device.md), Account flows and Approving a device) found five faults the person meets.

- The device list took each key device's row from the account's device read in the app's layer, which named nothing when the read failed. Every other device then read "Removed, keys not changed yet", and Finish went straight to the key change. The row and its tokens stayed, so a lost Mac kept reading what its teams hold, and a healthy Mac the person finished was rotated out.
- A Replace whose push failed on the network kept its change set as candidates for the next pass. Cancel dropped only the draft, so the replace applied later with no sheet open, and R' became the recovery key while the person thought the old one still worked. Genesis had the same fault, weaker: its candidates went up only with the next Set Up, which then failed with a generic error.
- N's cancel or "the words differ" that landed after A's approval applied met `request_closed`, which the cancel took as a session already closed. The server had bound N's key device to its row, and nothing revoked it.
- A recovery key that parsed but was not the account's current one read as `keys.signature`, which the apps word as a bad key from the server.
- A refusal of an approval read as a plain cancel one poll later, and a removal or replace asked again after a lost answer failed as `sync.not_allowed` even when the earlier one had done what was asked.

## Decision

- **The device list reads the rows.** `account_devices` reads `GET /v2/devices` through the sync transport and names each key device's row from it. A read that fails fails the list: no key device is shown on no row because a read did not load. A pass that only needs the key device ids reads `certified_key_devices`, from the state file alone.
- **A key device a row holds is never lost.** `begin_removal` refuses one with `sync.key_device_held`; its row goes first.
- **An unanswered key change is queued.** `finish_replace` returns `Applied` or `Queued`, and `finish_genesis` gains `Queued`. Unanswered means no answer, a 5xx, an answer that could not be read, or a refusal the next try gets past, such as a rate limit; a change tried before and never answered stays queued whatever the next try meets. A first push refused outright, as with a 4xx, applied nothing: its candidates go, so nothing of it goes up after a Cancel, and the draft stays for a retry with the same key. A queued change set goes up again, the same objects, on every pass until the server answers: a replace through its `key_pending` row as before, a genesis through `resume_genesis`, which sends this device's genesis candidates while no certificate the server served stands at `av` 1. The draft stays, so a retry from the sheet sends the same objects too. The apps keep the key on screen, say it takes effect once the device reaches the server, and hold Cancel while a push is out.
- **A queued replace tells the person when it applies.** When a later pass, or the resend before a new key change, applies it, the device raises its own `RecoveryKeyReplaced`, as it does when a pull follows another device's replace. One applied while the sheet is open raises none.
- **A late cancel takes the approval back.** When N's cancel meets `request_closed`, N reads the rows. If its row holds the key device it asked under, N revokes it as a refused approval does (0064) and its pending keys go. If the read fails, the approval a pull brought decides. With neither, N revokes anyway, which changes nothing on a row that holds another key device, and the session reads `Cancelled`: the words claim no approval this device cannot show. The session then reads `Withdrawn` with the person's reason, also while a revoke the network keeps failing waits for the next pass.
- **A refusal says why.** After N refuses an approval, the session reads `Refused` with the refusal's code rather than `Cancelled`. `Refused` and `Withdrawn` live in memory: the row keeps only that the session was cancelled, so an older build still reads it, and after a restart the session reads `Cancelled`.
- **A recovery key that is not the account's current one** is `sync.wrong_recovery_key`, at every place R is checked: removal, recovery, replace and a reset's cancel.
- **An earlier change that applied first.** A removal asked again after a lost answer, whose earlier rotation applied keeping exactly this device and the devices now ticked and still owing every member now marked, finishes as that rotation. Any other earlier change that applies first is `sync.earlier_change_applied`, from removal, replace and genesis alike, and nothing new starts.

## Consequences

- An offline device list shows its failure and Try Again, not a list of removed devices.
- A replace or genesis can no longer be cancelled once its push went out; the person keeps the key the sheet showed.
- Each list read costs one more `GET /v2/devices`.
- A refusal's words survive the poll that ended the session, but not a restart.

## Alternatives considered

- **A row standing of "unknown" per device.** Each device would show, but offline its name is unknown too, and a removal still needs the row: a failed list says the same thing more plainly.
- **Cancel drops the candidates.** A push that went unanswered may have applied, and 0054's rule that a new change set never stands in for one that applied would break.
- **Keep `Refused` and `Withdrawn` in the session row.** An older build refuses a row with an end code or a sent bit it does not know, which would fail every approval call after a downgrade.

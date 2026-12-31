// Every device has to reach the same verdict on a batch, so a change to one of these is a new version of the format.

/// The format of a log this crate writes and reads. A log names its format once, when it is made, and an app that does
/// not know it does not join.
pub const FORMAT: u32 = 1;

/// The longest text that opens in a session or grows by a batch of ours, in UTF-8 bytes.
pub const MAX_TEXT_BYTES: usize = 256 * 1024;

/// The longest text merging may reach. People who each stay under `MAX_TEXT_BYTES` can pass it together.
pub const MAX_MERGED_BYTES: usize = 512 * 1024;

/// One batch as JSON. Sealed, padded and in base64url it stays under the server's 512 KiB.
pub const MAX_BATCH_BYTES: usize = 256 * 1024;

/// In a batch, both as it was written and after a device adjusted it. A delete splits around what others typed in it.
pub const MAX_EDITS: usize = 4096;

/// What placing a batch may cost: the batches it has to pass, times the edits in it and in all of them. Checked before
/// the work, so a batch that costs too much costs nothing. An honest device is a few batches behind, not hundreds.
pub const MAX_PLACING: usize = 1_000_000;

pub const MAX_SELECTIONS: usize = 100;

/// How many batches may stand between the one a writer had seen and their own.
pub const MAX_BEHIND: usize = 500;

/// The server lets 20 people in. A tab that closed without a word still counts here until the app drops it.
pub const MAX_CURSORS: usize = 64;

pub const MAX_UNDO_STEPS: usize = 1000;

/// Edits walked to move the undo steps past one batch. The oldest steps that would take more are dropped.
pub const MAX_UNDO_WORK: usize = 1_000_000;

/// Text the undo list holds, in UTF-16 units.
pub const MAX_UNDO_UNITS: usize = 1024 * 1024;

/// One snapshot as JSON. Every character of its text may need six bytes.
pub const MAX_SNAPSHOT_BYTES: usize = 6 * MAX_MERGED_BYTES + 4096;

/// How many `saving` hashes a snapshot carries on.
pub const MAX_SAVING: usize = 10;

/// The largest whole number JSON keeps exact everywhere.
pub const MAX_NUMBER: u64 = (1 << 53) - 1;

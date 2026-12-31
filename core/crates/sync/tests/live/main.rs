// Live editing on the device (0164): what it keeps of a session between two runs.

#![expect(
    clippy::unwrap_used,
    reason = "the setup helpers fail a test the way the test functions themselves do"
)]

mod drafts;

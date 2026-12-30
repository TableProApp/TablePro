//! Kafka against a real broker. There is no shared Kafka fixture yet, so
//! these read the bootstrap address from `TABLEPRO_KAFKA_BOOTSTRAP` and are
//! ignored without one.

#![expect(
    clippy::expect_used,
    reason = "the setup helpers fail a test the way the test functions themselves do"
)]

mod support;
mod topics;

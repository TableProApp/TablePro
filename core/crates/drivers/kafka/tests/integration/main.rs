//! Kafka against a real broker that each test starts with `KafkaFixture`,
//! ignored without Docker.

#![expect(
    clippy::expect_used,
    reason = "the setup helpers fail a test the way the test functions themselves do"
)]

mod kafka_live;
mod support;
mod topics;

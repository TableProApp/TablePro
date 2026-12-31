use std::sync::Arc;

use rskafka::client::Client;
use rskafka::client::partition::{OffsetAt, PartitionClient, UnknownTopicHandling};
use rskafka::record::RecordAndOffset;
use tablepro_core::{DriverError, LossPhase};

use crate::errors::map_error;

/// One topic the cluster lists, and the partitions it is split across.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TopicMeta {
    pub(crate) name: String,
    pub(crate) partitions: Vec<i32>,
}

/// The offsets a partition holds right now: the first message still kept,
/// and one past the last. Their difference is the message count, which
/// retention and compaction make a snapshot rather than a fact.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PartitionBounds {
    pub(crate) earliest: i64,
    pub(crate) latest: i64,
}

impl PartitionBounds {
    pub(crate) fn message_count(&self) -> u64 {
        u64::try_from(self.latest - self.earliest).unwrap_or(0)
    }
}

/// The rskafka client, the one handle every read of a connection shares.
///
/// rskafka multiplexes its own broker connections, so a slow fetch holds
/// up nothing else, and the client is cheap to clone across calls.
pub(crate) struct KafkaClient {
    inner: Client,
}

impl KafkaClient {
    pub(crate) fn new(inner: Client) -> Self {
        Self { inner }
    }

    /// Every topic the cluster lists, internal ones included, each with
    /// its partitions. The cheapest round trip that proves the link works,
    /// so `probe` reads it too.
    pub(crate) async fn list_topics(&self) -> Result<Vec<TopicMeta>, DriverError> {
        let topics = self
            .inner
            .list_topics()
            .await
            .map_err(|error| map_error(&error, LossPhase::Statement))?;
        Ok(topics
            .into_iter()
            .map(|topic| TopicMeta {
                name: topic.name,
                // rskafka gives the partitions as a sorted BTreeSet.
                partitions: topic.partitions.into_iter().collect(),
            })
            .collect())
    }

    async fn partition(&self, topic: &str, partition: i32) -> Result<Arc<PartitionClient>, DriverError> {
        self.inner
            .partition_client(topic.to_owned(), partition, UnknownTopicHandling::Error)
            .await
            .map(Arc::new)
            .map_err(|error| map_error(&error, LossPhase::Statement))
    }

    pub(crate) async fn bounds(&self, topic: &str, partition: i32) -> Result<PartitionBounds, DriverError> {
        let client = self.partition(topic, partition).await?;
        let earliest = client
            .get_offset(OffsetAt::Earliest)
            .await
            .map_err(|error| map_error(&error, LossPhase::Statement))?;
        let latest = client
            .get_offset(OffsetAt::Latest)
            .await
            .map_err(|error| map_error(&error, LossPhase::Statement))?;
        Ok(PartitionBounds { earliest, latest })
    }

    /// At most `max` records from `partition`, starting at `offset`. A
    /// `max_wait` of zero returns what is there without blocking the
    /// broker, which is how a bounded window reads without a server-side
    /// cancel.
    pub(crate) async fn fetch(
        &self,
        topic: &str,
        partition: i32,
        offset: i64,
        max_bytes: i32,
    ) -> Result<Vec<RecordAndOffset>, DriverError> {
        let client = self.partition(topic, partition).await?;
        let (records, _watermark) = client
            .fetch_records(offset, 1..max_bytes, 0)
            .await
            .map_err(|error| map_error(&error, LossPhase::Statement))?;
        Ok(records)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_partition_count_is_latest_minus_earliest() {
        let bounds = PartitionBounds {
            earliest: 40,
            latest: 100,
        };

        assert_eq!(bounds.message_count(), 60);
    }

    #[test]
    fn an_empty_or_compacted_partition_counts_as_none_below_zero() {
        let bounds = PartitionBounds {
            earliest: 100,
            latest: 100,
        };

        assert_eq!(bounds.message_count(), 0);
    }
}

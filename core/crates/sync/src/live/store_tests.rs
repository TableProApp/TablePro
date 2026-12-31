use async_trait::async_trait;

use super::*;
use crate::api::device_store::DeviceStoreError;

struct NoStore;

#[async_trait]
impl HostDeviceStore for NoStore {
    async fn load(&self, _: DeviceItem) -> Result<Option<Zeroizing<Vec<u8>>>, DeviceStoreError> {
        Ok(None)
    }

    async fn store(&self, _: DeviceItem, _: Zeroizing<Vec<u8>>) -> Result<(), DeviceStoreError> {
        Ok(())
    }

    async fn delete(&self, _: DeviceItem) -> Result<(), DeviceStoreError> {
        Ok(())
    }

    async fn account_items(&self, _: &Origin, _: AccountId) -> Result<Vec<DeviceItem>, DeviceStoreError> {
        Ok(Vec::new())
    }
}

// The seal opens under the format the row says, and only then does the parser of that format refuse what is inside.
#[test]
fn a_row_of_another_format_opens_under_its_own_and_not_under_this_build_s() {
    let origin = Origin::parse("https://api.tablepro.app").unwrap();
    let drafts = LiveDrafts::at(
        Path::new("nowhere"),
        origin,
        AccountId(Uuid::from_u128(1)),
        Arc::new(NoStore),
    );
    let place = QueryPlace {
        vault: TeamId(Uuid::from_u128(2)),
        record_id: "a".to_owned(),
    };
    let key = DraftKey::random().unwrap();
    let refused = |sealed_as: u32, says: u32| {
        let sealed = seal_draft(&key, &drafts.place(&place), sealed_as, b"{}").unwrap();
        let row = SealedRow {
            place: place.clone(),
            format: i64::from(says),
            nonce: sealed.nonce.to_vec(),
            ct: sealed.ct,
        };
        drafts.draft_in(&key, &row).unwrap_err().code()
    };

    let not_a_draft = SyncError::Malformed { what: "live draft" }.code();
    for format in [0, FORMAT, FORMAT + 1] {
        assert_eq!(refused(format, format), not_a_draft, "{format}");
        assert_ne!(refused(format, format + 1), not_a_draft, "{format}");
    }
}

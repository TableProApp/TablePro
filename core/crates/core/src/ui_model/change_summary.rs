// What a save would do, counted in rows: the pending bar's count and its breakdown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct ChangeSummary {
    pub inserted: u64,
    pub updated: u64,
    pub deleted: u64,
}

impl ChangeSummary {
    pub fn total(self) -> u64 {
        self.inserted.saturating_add(self.updated).saturating_add(self.deleted)
    }

    pub fn is_empty(self) -> bool {
        self.total() == 0
    }

    // How many of the three counts are not zero; a breakdown of one kind says nothing the total does not.
    pub fn kinds(self) -> usize {
        [self.inserted, self.updated, self.deleted]
            .into_iter()
            .filter(|count| *count > 0)
            .count()
    }

    pub fn adding(self, other: Self) -> Self {
        Self {
            inserted: self.inserted.saturating_add(other.inserted),
            updated: self.updated.saturating_add(other.updated),
            deleted: self.deleted.saturating_add(other.deleted),
        }
    }
}

// The changes to one table, view or other object, for a review that spans several.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ObjectChanges {
    pub schema: Option<String>,
    pub name: String,
    pub changes: ChangeSummary,
}

impl ObjectChanges {
    pub fn total(objects: &[Self]) -> ChangeSummary {
        objects
            .iter()
            .fold(ChangeSummary::default(), |sum, object| sum.adding(object.changes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(inserted: u64, updated: u64, deleted: u64) -> ChangeSummary {
        ChangeSummary {
            inserted,
            updated,
            deleted,
        }
    }

    #[test]
    fn the_total_counts_every_row() {
        assert_eq!(summary(2, 3, 1).total(), 6);
        assert!(summary(0, 0, 0).is_empty());
        assert!(!summary(0, 0, 1).is_empty());
    }

    #[test]
    fn kinds_count_the_parts_a_breakdown_names() {
        assert_eq!(summary(0, 3, 0).kinds(), 1);
        assert_eq!(summary(0, 2, 1).kinds(), 2);
        assert_eq!(summary(1, 1, 1).kinds(), 3);
        assert_eq!(summary(0, 0, 0).kinds(), 0);
    }

    #[test]
    fn objects_add_up_and_saturate() {
        let objects = [
            ObjectChanges {
                schema: Some("public".to_owned()),
                name: "users".to_owned(),
                changes: summary(1, 2, 0),
            },
            ObjectChanges {
                schema: None,
                name: "orders".to_owned(),
                changes: summary(0, u64::MAX, 4),
            },
        ];

        assert_eq!(ObjectChanges::total(&objects), summary(1, u64::MAX, 4));
        assert_eq!(ObjectChanges::total(&objects).total(), u64::MAX);
    }
}

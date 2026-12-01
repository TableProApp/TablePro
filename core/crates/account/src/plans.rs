// Which plan includes each feature, from the catalog GET /v2/pricing serves. The apps gate by feature codes only and
// know no plan (0016, 0099): which plan has which code is Polar's metadata, so a gate that names a plan reads it here.

use std::collections::BTreeSet;

use tablepro_cloud_api::v2::types::Pricing;

// A renewal adds updates to a Pro license the buyer holds and unlocks no feature.
const LICENSE: &str = "license";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlanCatalog {
    // Each plan on sale and the codes it unlocks, once per plan whatever its cycles.
    plans: Vec<(String, BTreeSet<String>)>,
}

impl PlanCatalog {
    pub fn new<P, F>(plans: impl IntoIterator<Item = (P, F)>) -> Self
    where
        P: Into<String>,
        F: IntoIterator,
        F::Item: Into<String>,
    {
        let mut catalog = Self::default();
        for (plan, features) in plans {
            let plan = plan.into();
            let features: BTreeSet<String> = features.into_iter().map(Into::into).collect();
            match catalog.plans.iter_mut().find(|(held, _)| *held == plan) {
                Some((_, held)) => held.extend(features),
                None => catalog.plans.push((plan, features)),
            }
        }
        catalog
    }

    pub fn of(pricing: &Pricing) -> Self {
        Self::new(
            pricing
                .plans
                .iter()
                .filter(|price| price.kind == LICENSE)
                .map(|price| (price.plan.clone(), price.features.clone())),
        )
    }

    // Of the plans that unlock the feature, the one that unlocks the fewest codes, so a feature Pro has is never sold
    // as Team. None for a code no plan unlocks.
    pub fn plan_for(&self, feature: &str) -> Option<&str> {
        self.plans
            .iter()
            .filter(|(_, features)| features.contains(feature))
            .min_by(|(a, a_features), (b, b_features)| a_features.len().cmp(&b_features.len()).then_with(|| a.cmp(b)))
            .map(|(plan, _)| plan.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRO: [&str; 10] = [
        "compare_sync",
        "data_rewind",
        "encrypted_export",
        "env_var_references",
        "icloud_sync",
        "linked_folders",
        "query_insights",
        "result_charts",
        "service_sync",
        "shared_links",
    ];

    // GET /v2/pricing on 2026-12-01: Pro on three cycles, Team on two, and Team alone has the team features.
    fn today() -> PlanCatalog {
        let team: Vec<&str> = PRO.iter().copied().chain(["team_catalog", "team_library"]).collect();
        PlanCatalog::new([
            ("starter", PRO.to_vec()),
            ("starter", PRO.to_vec()),
            ("starter", PRO.to_vec()),
            ("team", team.clone()),
            ("team", team),
        ])
    }

    #[test]
    fn a_team_feature_names_team_and_every_other_names_pro() {
        let catalog = today();

        assert_eq!(catalog.plan_for("team_library"), Some("team"));
        assert_eq!(catalog.plan_for("team_catalog"), Some("team"));
        for feature in PRO {
            assert_eq!(catalog.plan_for(feature), Some("starter"), "{feature}");
        }
        assert_eq!(catalog.plan_for("newer_feature"), None);
        assert_eq!(PlanCatalog::default().plan_for("team_library"), None);
    }

    #[test]
    fn the_catalog_decides_not_the_plan_names() {
        let catalog = PlanCatalog::new([
            ("team", vec!["team_library"]),
            ("starter", vec!["team_library", "data_rewind"]),
        ]);

        assert_eq!(catalog.plan_for("team_library"), Some("team"));
        assert_eq!(catalog.plan_for("data_rewind"), Some("starter"));
    }

    #[test]
    fn a_renewal_unlocks_nothing() {
        let pricing: Pricing = serde_json::from_value(serde_json::json!({
            "country": "VN",
            "on_sale": true,
            "education": {"open": false},
            "plans": [
                price("starter", "license", &["data_rewind"]),
                price("starter", "renewal", &["team_library"]),
                price("team", "license", &["data_rewind", "team_library"]),
            ],
        }))
        .expect("a catalog");

        let catalog = PlanCatalog::of(&pricing);

        assert_eq!(catalog.plan_for("team_library"), Some("team"));
        assert_eq!(catalog.plan_for("data_rewind"), Some("starter"));
    }

    fn price(plan: &str, kind: &str, features: &[&str]) -> serde_json::Value {
        serde_json::json!({
            "plan": plan,
            "cycle": "yearly",
            "kind": kind,
            "currency": "USD",
            "amount": 3900,
            "per_seat": false,
            "min_seats": 1,
            "max_seats": 1,
            "features": features,
            "discount_percent": 0,
            "discounted_amount": 3900,
            "discounted_total": 3900,
        })
    }
}

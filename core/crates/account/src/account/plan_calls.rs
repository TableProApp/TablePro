use std::sync::Arc;

use tablepro_cloud_api::{Bearer, answer_error};
use tokio::sync::watch;

use super::Account;
use crate::account_error::AccountError;
use crate::plans::PlanCatalog;
use crate::support::{self, Purchase, Referrer};

// A company server's license is its organization's, so it names no plan to buy. A development stack serves its own
// catalog, as tablepro.app does.
impl Account {
    pub fn plans(&self) -> watch::Receiver<Option<Arc<PlanCatalog>>> {
        self.inner.plans.subscribe()
    }

    // The plan a gate names for a feature: None on a company server, before the catalog is read, or for a code no plan
    // unlocks.
    pub fn plan_for(&self, feature: &str) -> Option<String> {
        if self.server().is_company {
            return None;
        }
        self.inner.plans.borrow().as_ref()?.plan_for(feature).map(str::to_owned)
    }

    // Where Buy a License opens for this account now, a gate's with the plan that unlocks its feature.
    pub fn purchase(&self, referrer: &Referrer) -> Purchase {
        let plan = match referrer {
            Referrer::Gate(feature) => self.plan_for(feature),
            _ => None,
        };
        support::purchase(&self.status().borrow(), &self.server(), referrer, plan.as_deref())
    }

    // Once a run, unsigned: the catalog changes only with a release of the plans.
    pub async fn read_plans(&self) -> Result<(), AccountError> {
        if self.inner.plans.borrow().is_some() || self.server().is_company {
            return Ok(());
        }
        self.reachable()?;
        let pricing = match self.api(Bearer::public()).get_pricing().await {
            Ok(answer) => answer.into_inner(),
            Err(error) => return Err(answer_error(error).await.into()),
        };
        self.reachable()?;
        self.inner.plans.send_replace(Some(Arc::new(PlanCatalog::of(&pricing))));
        Ok(())
    }
}

use std::time::Duration;

use chrono::{Datelike, NaiveDate};
use tablepro_account::support::{self, AskAnswer, Purchase, PurchasePage, Referrer, SupportAskState, SupportPage};

// A local calendar date: the app reads its own clock and time zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct CalendarDay {
    pub year: i32,
    // From 1.
    pub month: u32,
    // From 1.
    pub day: u32,
}

// What the app keeps of the ask in its own settings store, read back and written whole around each call.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SupportAskStateInfo {
    pub usage_days: u32,
    pub last_usage_day: Option<CalendarDay>,
    pub completed_queries: u32,
    // Oldest first.
    pub asked_days: Vec<CalendarDay>,
    pub usage_days_at_last_ask: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct SupportAskTimingInfo {
    pub launch_quiet_seconds: u64,
    pub input_idle_seconds: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SupportAskAnswerTag {
    Buy,
    NotNow,
    SignIn,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SupportReferrerArg {
    Ask,
    Support,
    Sidebar,
    Welcome,
    About,
    Settings,
    Share,
    Gate { feature: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SupportPageTag {
    Pricing,
    Sponsors,
}

// Where Buy a License opens, which the app's hint names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PurchasePageTag {
    // The account portal's checkout, which buys for the account signed in there.
    Checkout,
    Pricing,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PurchaseInfo {
    pub page: PurchasePageTag,
    pub url: String,
}

// The same state when `today` is no date.
#[uniffi::export]
pub fn support_ask_recorded_use(state: SupportAskStateInfo, today: CalendarDay) -> SupportAskStateInfo {
    match today.date() {
        Some(today) => SupportAskState::from(state).recorded_use(today).into(),
        None => state,
    }
}

// A query that finished without an error.
#[uniffi::export]
pub fn support_ask_recorded_query(state: SupportAskStateInfo) -> SupportAskStateInfo {
    SupportAskState::from(state).recorded_query().into()
}

#[uniffi::export]
pub fn support_ask_recorded_ask(state: SupportAskStateInfo, today: CalendarDay) -> SupportAskStateInfo {
    match today.date() {
        Some(today) => SupportAskState::from(state).asked(today).into(),
        None => state,
    }
}

// A stored day that is no date is left out; a `today` that is no date is never due.
#[uniffi::export]
pub fn support_ask_is_due(state: SupportAskStateInfo, has_paid: bool, today: CalendarDay) -> bool {
    today
        .date()
        .is_some_and(|today| SupportAskState::from(state).is_due(has_paid, today))
}

#[uniffi::export]
pub fn support_ask_is_quiet(seconds_since_launch: f64, seconds_since_input: f64, busy: bool) -> bool {
    match (
        Duration::try_from_secs_f64(seconds_since_launch),
        Duration::try_from_secs_f64(seconds_since_input),
    ) {
        (Ok(since_launch), Ok(since_input)) => support::is_quiet_moment(since_launch, since_input, busy),
        _ => false,
    }
}

// How long the app waits after launch and after the last input, for the timers it sets before asking again.
#[uniffi::export]
pub fn support_ask_timing() -> SupportAskTimingInfo {
    SupportAskTimingInfo {
        launch_quiet_seconds: support::LAUNCH_QUIET_PERIOD.as_secs(),
        input_idle_seconds: support::INPUT_IDLE_PERIOD.as_secs(),
    }
}

#[uniffi::export]
pub fn support_ask_answer_code(answer: SupportAskAnswerTag) -> String {
    AskAnswer::from(answer).code().to_owned()
}

// What usage data names the place a purchase link was clicked.
#[uniffi::export]
pub fn support_referrer_code(referrer: SupportReferrerArg) -> String {
    Referrer::from(referrer).code()
}

#[uniffi::export]
pub fn support_page_url(page: SupportPageTag, referrer: SupportReferrerArg) -> String {
    support::page_url(page.into(), &referrer.into())
}

// Before the account has opened, or where it could not; `AccountService::purchase` once it has.
#[uniffi::export]
pub fn support_purchase_signed_out(referrer: SupportReferrerArg) -> PurchaseInfo {
    Purchase::signed_out(&referrer.into()).into()
}

#[uniffi::export]
pub fn licensing_guide_url() -> String {
    support::LICENSING_GUIDE.to_owned()
}

impl CalendarDay {
    fn date(self) -> Option<NaiveDate> {
        NaiveDate::from_ymd_opt(self.year, self.month, self.day)
    }
}

impl From<NaiveDate> for CalendarDay {
    fn from(date: NaiveDate) -> Self {
        Self {
            year: date.year(),
            month: date.month(),
            day: date.day(),
        }
    }
}

impl From<SupportAskState> for SupportAskStateInfo {
    fn from(state: SupportAskState) -> Self {
        Self {
            usage_days: state.usage_days,
            last_usage_day: state.last_usage_day.map(CalendarDay::from),
            completed_queries: state.completed_queries,
            asked_days: state.asked_days.into_iter().map(CalendarDay::from).collect(),
            usage_days_at_last_ask: state.usage_days_at_last_ask,
        }
    }
}

impl From<SupportAskStateInfo> for SupportAskState {
    fn from(state: SupportAskStateInfo) -> Self {
        Self {
            usage_days: state.usage_days,
            last_usage_day: state.last_usage_day.and_then(CalendarDay::date),
            completed_queries: state.completed_queries,
            asked_days: state.asked_days.into_iter().filter_map(CalendarDay::date).collect(),
            usage_days_at_last_ask: state.usage_days_at_last_ask,
        }
    }
}

impl From<SupportAskAnswerTag> for AskAnswer {
    fn from(answer: SupportAskAnswerTag) -> Self {
        match answer {
            SupportAskAnswerTag::Buy => Self::Buy,
            SupportAskAnswerTag::NotNow => Self::NotNow,
            SupportAskAnswerTag::SignIn => Self::SignIn,
        }
    }
}

impl From<SupportReferrerArg> for Referrer {
    fn from(referrer: SupportReferrerArg) -> Self {
        match referrer {
            SupportReferrerArg::Ask => Self::Ask,
            SupportReferrerArg::Support => Self::Support,
            SupportReferrerArg::Sidebar => Self::Sidebar,
            SupportReferrerArg::Welcome => Self::Welcome,
            SupportReferrerArg::About => Self::About,
            SupportReferrerArg::Settings => Self::Settings,
            SupportReferrerArg::Share => Self::Share,
            SupportReferrerArg::Gate { feature } => Self::Gate(feature),
        }
    }
}

impl From<Purchase> for PurchaseInfo {
    fn from(purchase: Purchase) -> Self {
        Self {
            page: match purchase.page {
                PurchasePage::Checkout => PurchasePageTag::Checkout,
                PurchasePage::Pricing => PurchasePageTag::Pricing,
            },
            url: purchase.url,
        }
    }
}

impl From<SupportPageTag> for SupportPage {
    fn from(page: SupportPageTag) -> Self {
        match page {
            SupportPageTag::Pricing => Self::Pricing,
            SupportPageTag::Sponsors => Self::Sponsors,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TODAY: CalendarDay = CalendarDay {
        year: 2026,
        month: 11,
        day: 29,
    };

    const NONSENSE: CalendarDay = CalendarDay {
        year: 2026,
        month: 13,
        day: 1,
    };

    fn ready() -> SupportAskStateInfo {
        SupportAskStateInfo {
            usage_days: 7,
            last_usage_day: Some(TODAY),
            completed_queries: 10,
            asked_days: Vec::new(),
            usage_days_at_last_ask: 0,
        }
    }

    #[test]
    fn a_day_that_is_no_date_changes_nothing() {
        assert_eq!(support_ask_recorded_use(ready(), NONSENSE), ready());
        assert_eq!(support_ask_recorded_ask(ready(), NONSENSE), ready());
        assert!(!support_ask_is_due(ready(), false, NONSENSE));
    }

    // An older build kept the day it asked; a stored day that is no date must not block the ask for good.
    #[test]
    fn a_stored_day_that_is_no_date_is_left_out() {
        let stored = SupportAskStateInfo {
            asked_days: vec![NONSENSE],
            ..ready()
        };

        assert!(support_ask_is_due(stored, false, TODAY));
    }

    #[test]
    fn an_ask_is_recorded_with_the_usage_it_came_at() {
        let asked = support_ask_recorded_ask(support_ask_recorded_query(ready()), TODAY);

        assert_eq!(asked.completed_queries, 11);
        assert_eq!(asked.asked_days, [TODAY]);
        assert_eq!(asked.usage_days_at_last_ask, 7);
        assert!(!support_ask_is_due(asked, false, TODAY));
    }

    #[test]
    fn a_negative_or_endless_wait_is_never_quiet() {
        let timing = support_ask_timing();

        assert_eq!((timing.launch_quiet_seconds, timing.input_idle_seconds), (120, 2));
        assert!(!support_ask_is_quiet(-1.0, 5.0, false));
        assert!(!support_ask_is_quiet(f64::NAN, 5.0, false));
        assert!(!support_ask_is_quiet(120.0, f64::INFINITY, false));
        assert!(support_ask_is_quiet(120.0, 2.0, false));
    }

    #[test]
    fn a_gate_link_names_its_feature() {
        assert_eq!(
            support_page_url(
                SupportPageTag::Pricing,
                SupportReferrerArg::Gate {
                    feature: "data_rewind".to_owned()
                }
            ),
            "https://tablepro.app/?ref=app-gate-data-rewind#pricing"
        );
    }

    #[test]
    fn without_an_account_a_purchase_opens_the_pricing_page() {
        assert_eq!(
            support_purchase_signed_out(SupportReferrerArg::Settings),
            PurchaseInfo {
                page: PurchasePageTag::Pricing,
                url: "https://tablepro.app/?ref=app-settings#pricing".to_owned(),
            }
        );
    }
}

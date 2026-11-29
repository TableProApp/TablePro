use std::time::Duration;

use chrono::{Datelike, NaiveDate};
use tablepro_account::support::{self, AskAnswer, Referrer, SupportPage, UsageDays};

// A local calendar date: the app reads its own clock and time zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct CalendarDay {
    pub year: i32,
    // From 1.
    pub month: u32,
    // From 1.
    pub day: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct UsageDaysInfo {
    pub count: u32,
    pub last_day: Option<CalendarDay>,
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

// The same usage when `today` is no date.
#[uniffi::export]
pub fn usage_days_recorded(usage: UsageDaysInfo, today: CalendarDay) -> UsageDaysInfo {
    let Some(today) = today.date() else {
        return usage;
    };
    UsageDays {
        count: usage.count,
        last_day: usage.last_day.and_then(CalendarDay::date),
    }
    .recorded(today)
    .into()
}

// A stored day that is no date reads as never asked; a `today` that is no date is never due.
#[uniffi::export]
pub fn support_ask_is_due(
    usage_days: u32,
    last_asked: Option<CalendarDay>,
    has_paid: bool,
    today: CalendarDay,
) -> bool {
    today
        .date()
        .is_some_and(|today| support::ask_is_due(usage_days, last_asked.and_then(CalendarDay::date), has_paid, today))
}

#[uniffi::export]
pub fn support_ask_is_quiet(seconds_since_launch: f64, busy: bool) -> bool {
    Duration::try_from_secs_f64(seconds_since_launch)
        .is_ok_and(|since_launch| support::is_quiet_moment(since_launch, busy))
}

#[uniffi::export]
pub fn support_ask_quiet_period_seconds() -> u64 {
    support::LAUNCH_QUIET_PERIOD.as_secs()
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

impl From<UsageDays> for UsageDaysInfo {
    fn from(usage: UsageDays) -> Self {
        Self {
            count: usage.count,
            last_day: usage.last_day.map(CalendarDay::from),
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

    #[test]
    fn a_day_that_is_no_date_changes_nothing() {
        let usage = UsageDaysInfo {
            count: 3,
            last_day: Some(TODAY),
        };
        let nonsense = CalendarDay {
            year: 2026,
            month: 13,
            day: 1,
        };

        assert_eq!(usage_days_recorded(usage, nonsense), usage);
        assert!(!support_ask_is_due(40, None, false, nonsense));
        assert!(support_ask_is_due(40, Some(nonsense), false, TODAY));
    }

    #[test]
    fn a_new_day_counts() {
        let usage = usage_days_recorded(
            UsageDaysInfo {
                count: 3,
                last_day: Some(CalendarDay { day: 28, ..TODAY }),
            },
            TODAY,
        );

        assert_eq!(
            usage,
            UsageDaysInfo {
                count: 4,
                last_day: Some(TODAY)
            }
        );
    }

    #[test]
    fn a_negative_or_endless_wait_is_never_quiet() {
        assert!(!support_ask_is_quiet(-1.0, false));
        assert!(!support_ask_is_quiet(f64::NAN, false));
        assert_eq!(support_ask_quiet_period_seconds(), 300);
        assert!(support_ask_is_quiet(300.0, false));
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
}

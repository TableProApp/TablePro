//! Who TablePro asks to buy a license, when, and where every purchase or support link goes.
//!
//! Each app stores the counts its own way and draws the ask with its own control; the rules and the links are here
//! once, so every app asks the same people on the same days and every order says where it came from.

use std::time::Duration;

use chrono::{Days, NaiveDate};

use crate::account_status::{AccountStatus, EntitlementProblem};
use crate::server::ServerInfo;

// A person who has made TablePro part of their weeks, not someone trying it.
pub const FIRST_ASK_DAY: u32 = 30;
// At most four asks a year.
pub const DAYS_BETWEEN_ASKS: u64 = 90;
// Someone who just launched the app came to do something; the ask waits until they have.
pub const LAUNCH_QUIET_PERIOD: Duration = Duration::from_secs(5 * 60);

pub const LICENSING_GUIDE: &str = "https://docs.tablepro.app/features/licensing";

const PRICING_PAGE: &str = "https://tablepro.app/";
const SPONSORS_PAGE: &str = "https://github.com/sponsors/datlechin";

// Whether this person may have paid, so nothing asks them to buy: a license the entitlement names, lapsed or offline
// included; the device limit, which only a license meets; a signed-in account whose plan no refresh has read yet, such
// as a fourth device whose check after the device limit failed; or a company server, whose organization's license
// covers everyone on it. A development stack covers nobody, so a build against one asks as a release build does.
pub fn has_paid(status: &AccountStatus, server: &ServerInfo) -> bool {
    if server.is_company || status.past_device_limit() {
        return true;
    }
    match status.entitlement() {
        Some(entitlement) => !entitlement.claims().licenses.is_empty(),
        None => matches!(
            status,
            AccountStatus::SignedIn(signed_in) if matches!(signed_in.problem, Some(EntitlementProblem::RefreshFailed(_)))
        ),
    }
}

// The distinct local days TablePro was in use. A day is a calendar date, so counting it twice is harmless however
// often the app comes to the front. The count never leaves the computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UsageDays {
    pub count: u32,
    pub last_day: Option<NaiveDate>,
}

impl UsageDays {
    #[must_use]
    pub fn recorded(self, today: NaiveDate) -> Self {
        if self.last_day == Some(today) {
            return self;
        }
        Self {
            count: self.count.saturating_add(1),
            last_day: Some(today),
        }
    }
}

// The 30th day of use opens the ask, and each ask closes it for 90 days. The app records the day it showed, as it
// shows, so quitting while it shows still counts.
pub fn ask_is_due(usage_days: u32, last_asked: Option<NaiveDate>, has_paid: bool, today: NaiveDate) -> bool {
    if has_paid || usage_days < FIRST_ASK_DAY {
        return false;
    }
    let Some(last_asked) = last_asked else {
        return true;
    };
    last_asked
        .checked_add_days(Days::new(DAYS_BETWEEN_ASKS))
        .is_some_and(|next| today >= next)
}

// Never over work someone is waiting for, and never in the first minutes after launch.
pub fn is_quiet_moment(since_launch: Duration, busy: bool) -> bool {
    !busy && since_launch >= LAUNCH_QUIET_PERIOD
}

// How the ask was answered, as usage data names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskAnswer {
    Buy,
    NotNow,
    SignIn,
}

impl AskAnswer {
    pub fn code(self) -> &'static str {
        match self {
            Self::Buy => "buy",
            Self::NotNow => "not_now",
            Self::SignIn => "sign_in",
        }
    }
}

// Where a link was clicked. The site keeps the code with the order, so a code never changes once shipped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Referrer {
    Ask,
    Support,
    Sidebar,
    Welcome,
    About,
    Settings,
    Share,
    // A paid feature's gate, by its feature code.
    Gate(String),
}

impl Referrer {
    // Lowercase letters, digits and dashes only: what the site matches (`^app-[a-z0-9-]+$`) and what GitHub Sponsors
    // accepts.
    pub fn code(&self) -> String {
        match self {
            Self::Ask => "app-ask".to_owned(),
            Self::Support => "app-support".to_owned(),
            Self::Sidebar => "app-sidebar".to_owned(),
            Self::Welcome => "app-welcome".to_owned(),
            Self::About => "app-about".to_owned(),
            Self::Settings => "app-settings".to_owned(),
            Self::Share => "app-share".to_owned(),
            Self::Gate(feature) => {
                let slug: String = feature
                    .chars()
                    .filter_map(|character| match character {
                        'a'..='z' | '0'..='9' | '-' => Some(character),
                        'A'..='Z' => Some(character.to_ascii_lowercase()),
                        '_' => Some('-'),
                        _ => None,
                    })
                    .collect();
                format!("app-gate-{slug}")
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SupportPage {
    Pricing,
    Sponsors,
}

// Every referrer code is letters, digits and dashes, so it goes into the query as it is.
pub fn page_url(page: SupportPage, referrer: &Referrer) -> String {
    let code = referrer.code();
    match page {
        // The site reads the query, which must come before the fragment: inside `#pricing?ref=` nothing reads it.
        SupportPage::Pricing => format!("{PRICING_PAGE}?ref={code}#pricing"),
        // GitHub Sponsors ignores `ref` and reports `metadata_<key>` in its transaction export.
        SupportPage::Sponsors => format!("{SPONSORS_PAGE}?metadata_campaign={code}"),
    }
}

#[cfg(test)]
mod tests {
    use chrono::{TimeDelta, Utc};

    use super::*;
    use crate::account_error::AccountError;
    use crate::account_status::SignedIn;
    use crate::entitlement::{Entitlement, LicenseClaim};
    use crate::fakes;

    fn day(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("a date")
    }

    enum Kind {
        Production,
        Company,
        Development,
    }

    fn server(kind: Kind) -> ServerInfo {
        ServerInfo {
            api_origin: "https://api.tablepro.app".to_owned(),
            account_origin: None,
            host: "tablepro.app".to_owned(),
            is_production: matches!(kind, Kind::Production),
            is_company: matches!(kind, Kind::Company),
            is_managed: false,
            others_allowed: true,
        }
    }

    fn entitlement(licensed: bool, lasts: TimeDelta) -> Entitlement {
        let mut claims = fakes::claims(Utc::now() - TimeDelta::days(30), lasts, &[]);
        if licensed {
            claims.licenses.push(LicenseClaim {
                id: "lic_1".to_owned(),
                plan: "starter".to_owned(),
                cycle: "lifetime".to_owned(),
                source: "order".to_owned(),
                status: "active".to_owned(),
                renews_at: None,
                ends_at: None,
                team: None,
            });
        }
        fakes::entitlement(&claims).expect("an entitlement")
    }

    fn signed_in(entitlement: Option<Entitlement>, problem: Option<EntitlementProblem>) -> AccountStatus {
        AccountStatus::SignedIn(Box::new(SignedIn {
            entitlement,
            problem,
            remembered: true,
            session_id: None,
        }))
    }

    #[test]
    fn signed_out_and_free_accounts_have_not_paid() {
        let production = server(Kind::Production);

        assert!(!has_paid(&AccountStatus::SignedOut, &production));
        assert!(!has_paid(
            &signed_in(Some(entitlement(false, TimeDelta::days(60))), None),
            &production
        ));
        assert!(!has_paid(&signed_in(None, None), &production));
    }

    #[test]
    fn a_license_counts_even_once_it_lapsed() {
        let production = server(Kind::Production);
        let lapsed = entitlement(true, TimeDelta::days(1));

        assert!(has_paid(
            &signed_in(Some(entitlement(true, TimeDelta::days(60))), None),
            &production
        ));
        assert!(has_paid(
            &signed_in(Some(lapsed.clone()), Some(EntitlementProblem::Expired)),
            &production
        ));
        assert!(has_paid(&AccountStatus::Offline(Box::new(lapsed)), &production));
    }

    // A sign-in on a fourth device keeps no entitlement, yet the account holds a license.
    #[test]
    fn past_the_device_limit_has_paid() {
        let status = signed_in(None, Some(EntitlementProblem::DeviceLimitReached(Vec::new())));

        assert!(has_paid(&status, &server(Kind::Production)));
    }

    // The device limit names no license once a later check fails offline, and nothing then says the account is free.
    #[test]
    fn an_account_whose_plan_no_check_has_read_is_not_asked() {
        let unread = signed_in(
            None,
            Some(EntitlementProblem::RefreshFailed(AccountError::Unreachable(
                "offline".to_owned(),
            ))),
        );
        let free_and_offline = signed_in(
            Some(entitlement(false, TimeDelta::days(60))),
            Some(EntitlementProblem::RefreshFailed(AccountError::Unreachable(
                "offline".to_owned(),
            ))),
        );

        assert!(has_paid(&unread, &server(Kind::Production)));
        assert!(!has_paid(&free_and_offline, &server(Kind::Production)));
    }

    #[test]
    fn a_company_server_has_paid() {
        assert!(has_paid(&AccountStatus::SignedOut, &server(Kind::Company)));
    }

    #[test]
    fn a_development_stack_has_not_paid() {
        assert!(!has_paid(&AccountStatus::SignedOut, &server(Kind::Development)));
    }

    #[test]
    fn a_day_counts_once() {
        let first = UsageDays::default().recorded(day("2026-11-01"));
        let again = first.recorded(day("2026-11-01"));
        let next = again.recorded(day("2026-11-03"));

        assert_eq!(
            first,
            UsageDays {
                count: 1,
                last_day: Some(day("2026-11-01"))
            }
        );
        assert_eq!(again, first);
        assert_eq!(
            next,
            UsageDays {
                count: 2,
                last_day: Some(day("2026-11-03"))
            }
        );
    }

    #[test]
    fn the_first_ask_waits_for_the_thirtieth_day() {
        let today = day("2026-11-29");

        assert!(!ask_is_due(29, None, false, today));
        assert!(ask_is_due(30, None, false, today));
    }

    #[test]
    fn an_ask_comes_back_ninety_days_later() {
        let asked = day("2026-08-31");

        assert!(!ask_is_due(40, Some(asked), false, day("2026-11-28")));
        assert!(ask_is_due(40, Some(asked), false, day("2026-11-29")));
    }

    #[test]
    fn someone_who_paid_is_never_asked() {
        assert!(!ask_is_due(400, None, true, day("2026-11-29")));
    }

    #[test]
    fn the_ask_waits_out_the_launch_and_any_running_work() {
        assert!(!is_quiet_moment(LAUNCH_QUIET_PERIOD - Duration::from_secs(1), false));
        assert!(!is_quiet_moment(LAUNCH_QUIET_PERIOD, true));
        assert!(is_quiet_moment(LAUNCH_QUIET_PERIOD, false));
    }

    #[test]
    fn answers_keep_their_codes() {
        let codes: Vec<_> = [AskAnswer::Buy, AskAnswer::NotNow, AskAnswer::SignIn]
            .into_iter()
            .map(AskAnswer::code)
            .collect();

        assert_eq!(codes, ["buy", "not_now", "sign_in"]);
    }

    #[test]
    fn referrers_keep_their_codes() {
        let codes: Vec<_> = [
            Referrer::Ask,
            Referrer::Support,
            Referrer::Sidebar,
            Referrer::Welcome,
            Referrer::About,
            Referrer::Settings,
            Referrer::Share,
        ]
        .iter()
        .map(Referrer::code)
        .collect();

        assert_eq!(
            codes,
            [
                "app-ask",
                "app-support",
                "app-sidebar",
                "app-welcome",
                "app-about",
                "app-settings",
                "app-share"
            ]
        );
    }

    #[test]
    fn a_gate_names_its_feature_code() {
        assert_eq!(Referrer::Gate("icloud_sync".to_owned()).code(), "app-gate-icloud-sync");
        assert_eq!(
            Referrer::Gate("env_var_references".to_owned()).code(),
            "app-gate-env-var-references"
        );
        assert_eq!(Referrer::Gate("Odd code!".to_owned()).code(), "app-gate-oddcode");
    }

    #[test]
    fn the_pricing_link_puts_the_referrer_before_the_fragment() {
        assert_eq!(
            page_url(SupportPage::Pricing, &Referrer::Ask),
            "https://tablepro.app/?ref=app-ask#pricing"
        );
    }

    #[test]
    fn the_sponsor_link_carries_the_referrer() {
        assert_eq!(
            page_url(SupportPage::Sponsors, &Referrer::About),
            "https://github.com/sponsors/datlechin?metadata_campaign=app-about"
        );
    }
}

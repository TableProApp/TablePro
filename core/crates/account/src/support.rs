// Each app stores the counts its own way and draws the ask with its own control; the rules and the links are here once,
// so every app asks the same people on the same days and every order says where it came from.

use std::time::Duration;

use chrono::{Days, NaiveDate};
use url::Url;

use crate::account_status::{AccountStatus, EntitlementProblem};
use crate::server::ServerInfo;

// The first ask comes after a week of real use in which TablePro did its job: early, since most people who pay do so
// the first or second time they are asked, and after enough queries that the person has seen what they would pay for.
pub const FIRST_ASK_DAY: u32 = 7;
pub const FIRST_ASK_QUERIES: u32 = 10;
// The second ask follows soon after, once the person has kept using the app; later ones are a season apart.
pub const SECOND_ASK_AFTER_DAYS: u64 = 14;
pub const SECOND_ASK_MORE_USAGE_DAYS: u32 = 5;
pub const DAYS_BETWEEN_ASKS: u64 = 90;
pub const MAX_ASKS_PER_YEAR: usize = 4;
// Someone who just launched the app came to do something; the ask waits until they have.
pub const LAUNCH_QUIET_PERIOD: Duration = Duration::from_secs(2 * 60);
// A query that just finished is a natural break only once the person stops typing or clicking.
pub const INPUT_IDLE_PERIOD: Duration = Duration::from_secs(2);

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

// What each app keeps of the ask, in its own settings store; the count never leaves the computer. A day is a local
// calendar date, so recording it twice is harmless however often the app comes to the front.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SupportAskState {
    pub usage_days: u32,
    pub last_usage_day: Option<NaiveDate>,
    // Queries that finished without an error.
    pub completed_queries: u32,
    // The days the ask showed, oldest first; the last MAX_ASKS_PER_YEAR are enough to keep the yearly cap.
    pub asked_days: Vec<NaiveDate>,
    pub usage_days_at_last_ask: u32,
}

impl SupportAskState {
    #[must_use]
    pub fn recorded_use(mut self, today: NaiveDate) -> Self {
        if self.last_usage_day != Some(today) {
            self.usage_days = self.usage_days.saturating_add(1);
            self.last_usage_day = Some(today);
        }
        self
    }

    #[must_use]
    pub fn recorded_query(mut self) -> Self {
        self.completed_queries = self.completed_queries.saturating_add(1);
        self
    }

    // Recorded as the ask shows, so quitting while it shows still counts.
    #[must_use]
    pub fn asked(mut self, today: NaiveDate) -> Self {
        self.asked_days.push(today);
        let excess = self.asked_days.len().saturating_sub(MAX_ASKS_PER_YEAR);
        self.asked_days.drain(..excess);
        self.usage_days_at_last_ask = self.usage_days;
        self
    }

    pub fn is_due(&self, has_paid: bool, today: NaiveDate) -> bool {
        if has_paid {
            return false;
        }
        let Some(&last) = self.asked_days.last() else {
            return self.usage_days >= FIRST_ASK_DAY && self.completed_queries >= FIRST_ASK_QUERIES;
        };
        let year_ago = today.checked_sub_days(Days::new(365));
        let this_year = self
            .asked_days
            .iter()
            .filter(|day| year_ago.is_none_or(|start| **day > start))
            .count();
        if this_year >= MAX_ASKS_PER_YEAR {
            return false;
        }
        let (wait, more_use) = match self.asked_days.len() {
            1 => (SECOND_ASK_AFTER_DAYS, SECOND_ASK_MORE_USAGE_DAYS),
            _ => (DAYS_BETWEEN_ASKS, 0),
        };
        last.checked_add_days(Days::new(wait)).is_some_and(|next| today >= next)
            && self.usage_days >= self.usage_days_at_last_ask.saturating_add(more_use)
    }
}

// Never over work someone is waiting for, never in the first minutes after launch, and only once the person has
// paused after the query that just finished.
pub fn is_quiet_moment(since_launch: Duration, since_input: Duration, busy: bool) -> bool {
    !busy && since_launch >= LAUNCH_QUIET_PERIOD && since_input >= INPUT_IDLE_PERIOD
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

// Where Buy a License opens. Each app says which in the hint beside its label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PurchasePage {
    // The account portal's checkout, which buys for the account signed in there.
    Checkout,
    Pricing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Purchase {
    pub page: PurchasePage,
    pub url: String,
}

impl Purchase {
    // Before the account has opened, or where it could not.
    pub fn signed_out(referrer: &Referrer) -> Self {
        Self {
            page: PurchasePage::Pricing,
            url: page_url(SupportPage::Pricing, referrer),
        }
    }
}

// The pricing page checks out a guest, whose order goes to the account of the email that paid, so a signed-in account
// buys through its portal's checkout. A company server's portal sells nothing, and one whose discovery has not run
// names no portal yet. A development stack sells as tablepro.app does. `plan` is the plan a gate sells (0113); with
// none the checkout opens Pro.
pub fn purchase(status: &AccountStatus, server: &ServerInfo, referrer: &Referrer, plan: Option<&str>) -> Purchase {
    let AccountStatus::SignedIn(signed_in) = status else {
        return Purchase::signed_out(referrer);
    };
    // The portal compares it with the browser's own account and offers to switch; it reads nothing else by it.
    let account = signed_in
        .entitlement
        .as_ref()
        .map(|entitlement| entitlement.claims().sub.as_str());
    server
        .account_origin
        .as_deref()
        .filter(|_| !server.is_company)
        .and_then(|portal| checkout_url(portal, referrer, plan, account))
        .map_or_else(
            || Purchase::signed_out(referrer),
            |url| Purchase {
                page: PurchasePage::Checkout,
                url,
            },
        )
}

// The portal's `/buy` opens its checkout over Billing, as the server's own sign-in links do; `utm_source` keeps the
// place on the order as the pricing page's `ref` does.
fn checkout_url(portal: &str, referrer: &Referrer, plan: Option<&str>, account: Option<&str>) -> Option<String> {
    let mut url = Url::parse(portal).ok()?;
    url.path_segments_mut().ok()?.pop_if_empty().push("buy");
    {
        let mut query = url.query_pairs_mut();
        if let Some(plan) = plan {
            query.append_pair("plan", plan);
        }
        query.append_pair("utm_source", &referrer.code());
        if let Some(account) = account {
            query.append_pair("account", account);
        }
    }
    Some(url.into())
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
        let mut claims = fakes::claims(Utc::now() - TimeDelta::days(7), lasts, &[]);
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
            method: None,
        }))
    }

    #[test]
    fn signed_out_and_free_accounts_have_not_paid() {
        let production = server(Kind::Production);

        assert!(!has_paid(&AccountStatus::SignedOut, &production));
        assert!(!has_paid(
            &signed_in(Some(entitlement(false, TimeDelta::days(14))), None),
            &production
        ));
        assert!(!has_paid(&signed_in(None, None), &production));
    }

    #[test]
    fn a_license_counts_even_once_it_lapsed() {
        let production = server(Kind::Production);
        let lapsed = entitlement(true, TimeDelta::days(1));

        assert!(has_paid(
            &signed_in(Some(entitlement(true, TimeDelta::days(14))), None),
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
            Some(entitlement(false, TimeDelta::days(14))),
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

    fn ready() -> SupportAskState {
        SupportAskState {
            usage_days: FIRST_ASK_DAY,
            last_usage_day: Some(day("2026-11-29")),
            completed_queries: FIRST_ASK_QUERIES,
            ..SupportAskState::default()
        }
    }

    #[test]
    fn a_day_counts_once() {
        let first = SupportAskState::default().recorded_use(day("2026-11-01"));
        let again = first.clone().recorded_use(day("2026-11-01"));
        let next = again.clone().recorded_use(day("2026-11-03"));

        assert_eq!((first.usage_days, first.last_usage_day), (1, Some(day("2026-11-01"))));
        assert_eq!(again, first);
        assert_eq!((next.usage_days, next.last_usage_day), (2, Some(day("2026-11-03"))));
    }

    #[test]
    fn the_first_ask_waits_for_a_week_of_use_and_ten_queries() {
        let today = day("2026-11-29");
        let early = SupportAskState {
            usage_days: FIRST_ASK_DAY - 1,
            ..ready()
        };
        let idle = SupportAskState {
            completed_queries: FIRST_ASK_QUERIES - 1,
            ..ready()
        };

        assert!(!early.is_due(false, today));
        assert!(!idle.is_due(false, today));
        assert!(ready().is_due(false, today));
        assert!(!ready().is_due(true, today));
    }

    #[test]
    fn the_second_ask_follows_two_weeks_and_five_days_of_use_later() {
        let asked = ready().asked(day("2026-11-01"));
        let used = SupportAskState {
            usage_days: asked.usage_days + SECOND_ASK_MORE_USAGE_DAYS,
            ..asked.clone()
        };

        assert!(!used.is_due(false, day("2026-11-14")));
        assert!(used.is_due(false, day("2026-11-15")));
        assert!(!asked.is_due(false, day("2026-12-31")));
    }

    #[test]
    fn later_asks_are_ninety_days_apart() {
        let twice = ready().asked(day("2026-01-01")).asked(day("2026-01-15"));

        assert!(!twice.is_due(false, day("2026-04-14")));
        assert!(twice.is_due(false, day("2026-04-15")));
    }

    #[test]
    fn no_more_than_four_asks_in_a_year() {
        let four = ready()
            .asked(day("2026-01-01"))
            .asked(day("2026-01-15"))
            .asked(day("2026-04-15"))
            .asked(day("2026-07-14"));

        assert_eq!(four.asked_days.len(), MAX_ASKS_PER_YEAR);
        assert!(!four.is_due(false, day("2026-12-31")));
        assert!(four.is_due(false, day("2027-01-02")));
    }

    #[test]
    fn only_the_last_asks_are_kept() {
        let five = ready()
            .asked(day("2025-01-01"))
            .asked(day("2025-01-15"))
            .asked(day("2025-04-15"))
            .asked(day("2025-07-14"))
            .asked(day("2025-10-12"));

        assert_eq!(five.asked_days.first(), Some(&day("2025-01-15")));
        assert_eq!(five.asked_days.len(), MAX_ASKS_PER_YEAR);
    }

    #[test]
    fn the_ask_waits_out_the_launch_any_input_and_any_running_work() {
        let idle = INPUT_IDLE_PERIOD;
        assert!(!is_quiet_moment(
            LAUNCH_QUIET_PERIOD - Duration::from_secs(1),
            idle,
            false
        ));
        assert!(!is_quiet_moment(
            LAUNCH_QUIET_PERIOD,
            idle - Duration::from_millis(1),
            false
        ));
        assert!(!is_quiet_moment(LAUNCH_QUIET_PERIOD, idle, true));
        assert!(is_quiet_moment(LAUNCH_QUIET_PERIOD, idle, false));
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

    fn with_portal(kind: Kind, portal: &str) -> ServerInfo {
        ServerInfo {
            account_origin: Some(portal.to_owned()),
            ..server(kind)
        }
    }

    fn every_referrer() -> [Referrer; 8] {
        [
            Referrer::Ask,
            Referrer::Support,
            Referrer::Sidebar,
            Referrer::Welcome,
            Referrer::About,
            Referrer::Settings,
            Referrer::Share,
            Referrer::Gate("team_library".to_owned()),
        ]
    }

    #[test]
    fn signed_out_or_with_an_offline_file_every_purchase_opens_the_pricing_page() {
        let production = with_portal(Kind::Production, "https://account.tablepro.app");
        let offline = AccountStatus::Offline(Box::new(entitlement(true, TimeDelta::days(14))));

        for referrer in every_referrer() {
            let pricing = Purchase {
                page: PurchasePage::Pricing,
                url: page_url(SupportPage::Pricing, &referrer),
            };
            assert_eq!(
                purchase(&AccountStatus::SignedOut, &production, &referrer, Some("team")),
                pricing
            );
            assert_eq!(purchase(&offline, &production, &referrer, None), pricing);
            assert_eq!(Purchase::signed_out(&referrer), pricing);
        }
    }

    #[test]
    fn signed_in_every_purchase_opens_the_portal_checkout_tagged_with_the_place() {
        let production = with_portal(Kind::Production, "https://account.tablepro.app");

        for referrer in every_referrer() {
            assert_eq!(
                purchase(&signed_in(None, None), &production, &referrer, None),
                Purchase {
                    page: PurchasePage::Checkout,
                    url: format!("https://account.tablepro.app/buy?utm_source={}", referrer.code()),
                }
            );
        }
    }

    #[test]
    fn a_gate_buys_the_plan_that_unlocks_its_feature() {
        let production = with_portal(Kind::Production, "https://account.tablepro.app");
        let gate = Referrer::Gate("team_library".to_owned());

        assert_eq!(
            purchase(&signed_in(None, None), &production, &gate, Some("team")).url,
            "https://account.tablepro.app/buy?plan=team&utm_source=app-gate-team-library"
        );
        assert_eq!(
            purchase(&signed_in(None, None), &production, &gate, Some("a plan&b")).url,
            "https://account.tablepro.app/buy?plan=a+plan%26b&utm_source=app-gate-team-library"
        );
    }

    // The portal tells the person when the browser is signed in to another account, from this ID alone.
    #[test]
    fn the_checkout_names_the_account_the_app_is_signed_in_as() {
        let production = with_portal(Kind::Production, "https://account.tablepro.app");
        let free = signed_in(Some(entitlement(false, TimeDelta::days(14))), None);
        let gate = Referrer::Gate("team_library".to_owned());

        assert_eq!(
            purchase(&free, &production, &Referrer::Settings, None).url,
            "https://account.tablepro.app/buy?utm_source=app-settings&account=acct_01k8d6wk00f8xsr79e7x052rkk"
        );
        assert_eq!(
            purchase(&free, &production, &gate, Some("team")).url,
            "https://account.tablepro.app/buy?plan=team&utm_source=app-gate-team-library\
             &account=acct_01k8d6wk00f8xsr79e7x052rkk"
        );
        assert!(
            !purchase(
                &free,
                &with_portal(Kind::Company, "https://account.example.com"),
                &Referrer::Settings,
                None
            )
            .url
            .contains("acct_")
        );
    }

    #[test]
    fn a_development_stack_sells_through_its_own_portal() {
        let development = with_portal(Kind::Development, "http://account.localhost:5284");

        assert_eq!(
            purchase(&signed_in(None, None), &development, &Referrer::Settings, None),
            Purchase {
                page: PurchasePage::Checkout,
                url: "http://account.localhost:5284/buy?utm_source=app-settings".to_owned(),
            }
        );
    }

    // A company server's portal sells nothing, and before its discovery has run there is no portal to open.
    #[test]
    fn a_company_server_or_no_portal_opens_the_pricing_page() {
        let company = with_portal(Kind::Company, "https://account.example.com");
        let undiscovered = server(Kind::Company);
        let nameless = server(Kind::Production);

        for server in [company, undiscovered, nameless] {
            assert_eq!(
                purchase(&signed_in(None, None), &server, &Referrer::Settings, None),
                Purchase::signed_out(&Referrer::Settings)
            );
        }
    }
}

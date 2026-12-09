mod account_info;
mod account_service;
mod host_browser;
#[cfg(windows)]
mod machine_guid;
mod managed_policy;
mod secret_scan;
pub(crate) mod share;
mod support;
mod web_authenticator;

pub use account_info::{
    AccessTokenInfo, AccountStateTag, AccountStatusInfo, AppClientTag, DeviceInfo, EntitlementProblemTag,
    FeatureAccessTag, LicenseInfo, LicenseStateTag, MembershipInfo, ProfileInfo, ServerInfo, ServerLicenseInfo,
    SignOutCauseTag, StepUpChallengeInfo, TeamInfo,
};
pub use account_service::{AccountConfig, AccountListener, AccountService};
pub use host_browser::{HostBrowser, HostBrowserError};
pub use managed_policy::{
    ManagedPolicyArg, ManagedPolicyValues, PersonalSyncChoices, SyncProviderTag, personal_sync_choices,
    settled_sync_provider,
};
pub use secret_scan::{
    SecretHitInfo, SecretHitKindTag, scan_columns_for_secrets, scan_sql_for_secrets, share_token_from_link,
};
pub use share::{
    CreatedShareInfo, ShareExpiryTag, ShareInfo, ShareKindTag, ShareLimitsInfo, SharePageInfo, ShareRequestArg,
    ShareTeamInfo, SharedLinkInfo,
};
pub use support::{
    CalendarDay, PurchaseInfo, PurchasePageTag, SupportAskAnswerTag, SupportAskStateInfo, SupportAskTimingInfo,
    SupportPageTag, SupportReferrerArg, licensing_guide_url, support_ask_answer_code, support_ask_is_due,
    support_ask_is_quiet, support_ask_recorded_ask, support_ask_recorded_query, support_ask_recorded_use,
    support_ask_timing, support_page_url, support_purchase_signed_out, support_referrer_code,
};
pub use web_authenticator::HostWebAuthenticator;

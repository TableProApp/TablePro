// Which server the account signs in to: tablepro.app, a company server the person or the organization names (core
// ADRs 0044 and 0047), and the organization's policy when it could not be read (0055).

use std::rc::Rc;

use chrono::{DateTime, Utc};
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use tablepro_account::{Endpoints, License, LicenseState, ServerInfo};

use crate::i18n::{gettext, gettext_f};

const CONTINUE: &str = "continue";
const CANCEL: &str = "cancel";

// What the person typed, as the API origin the core runs discovery on. The core checks it again; this only turns
// "tablepro.example.com" into https://tablepro.example.com and refuses what is not an origin, so Continue stays off.
pub(crate) fn company_server_address(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() || text.contains(char::is_whitespace) {
        return None;
    }
    let with_scheme = match text.contains("://") {
        true => text.to_owned(),
        false => format!("https://{text}"),
    };
    let url = tablepro_account::Url::parse(&with_scheme).ok()?;
    let host = url.host_str()?.to_ascii_lowercase();
    let origin_only = url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && matches!(url.path(), "" | "/");
    // Only a server on this computer goes without TLS, as in a development stack.
    let scheme_allowed = match url.scheme() {
        "https" => true,
        "http" => loopback(&host),
        _ => false,
    };
    if !origin_only || !scheme_allowed || host.is_empty() {
        return None;
    }
    Some(url.origin().ascii_serialization())
}

// The hosts the core lets http reach: localhost and RFC 6761's *.localhost, 127.0.0.0/8 and ::1.
fn loopback(host: &str) -> bool {
    if host == "localhost" || host.ends_with(".localhost") || host == "[::1]" {
        return true;
    }
    host.parse::<std::net::Ipv4Addr>()
        .is_ok_and(|address| address.is_loopback())
}

pub(crate) fn sign_in_title(server: &ServerInfo) -> String {
    match server.is_company {
        false => gettext("Sign In to TablePro"),
        true => gettext_f("Sign In to {host}", &[("host", &server.host)]),
    }
}

pub(crate) fn sign_in_subtitle(server: &ServerInfo) -> String {
    match server.is_company {
        false => gettext("Use your plan on this computer. Everything else works without an account."),
        true => gettext("Your organization’s TablePro server."),
    }
}

// What the row under the sign-in offers: another server while the organization allows one, else where it holds the
// account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ServerChoice {
    UseCompanyServer,
    UseTableProServer { host: String },
    Managed { host: String },
    None,
}

// The core decides which servers the values allow; a choice they refuse since launch fails with its own sentence.
pub(crate) fn server_choice(server: &ServerInfo, signed_out: bool) -> ServerChoice {
    let company = server.is_company;
    match (server.is_production, company, server.others_allowed, signed_out) {
        (true, _, true, true) => ServerChoice::UseCompanyServer,
        (_, true, true, true) => ServerChoice::UseTableProServer {
            host: server.host.clone(),
        },
        (_, true, false, _) => ServerChoice::Managed {
            host: server.host.clone(),
        },
        _ => ServerChoice::None,
    }
}

// `chosen` gets the API origin of the server picked.
pub(crate) fn choice_row(
    choice: &ServerChoice,
    sensitive: bool,
    chosen: Rc<dyn Fn(Option<String>)>,
) -> Option<adw::ActionRow> {
    let (title, subtitle, button) = match choice {
        ServerChoice::UseCompanyServer => (
            gettext("Company Server"),
            gettext("Sign in to your organization’s own TablePro server."),
            Some(gettext("Use a Company Server…")),
        ),
        ServerChoice::UseTableProServer { host } => (
            gettext("Company Server"),
            host.clone(),
            Some(gettext("Use TablePro’s Server Instead")),
        ),
        ServerChoice::Managed { host } => (
            gettext("Account Server"),
            gettext_f("{host}, set by your organization", &[("host", host)]),
            None,
        ),
        ServerChoice::None => return None,
    };
    let row = adw::ActionRow::builder().title(title).subtitle(subtitle).build();
    let Some(label) = button else {
        return Some(row);
    };
    let button = gtk4::Button::builder()
        .label(label)
        .valign(gtk4::Align::Center)
        .sensitive(sensitive)
        .build();
    let company = matches!(choice, ServerChoice::UseCompanyServer);
    // tablepro.app by its origin: None would clear the person's pick and land on the organization's default server.
    button.connect_clicked(move |button| match company {
        true => ask_for_company_server(button, chosen.clone()),
        false => chosen(Some(Endpoints::production().api_origin())),
    });
    row.add_suffix(&button);
    Some(row)
}

fn ask_for_company_server(parent: &gtk4::Button, chosen: Rc<dyn Fn(Option<String>)>) {
    let (heading, body) = (
        gettext("Use a Company Server"),
        gettext("Enter the address of your organization’s TablePro server. Your administrator has it."),
    );
    let dialog = adw::AlertDialog::new(Some(heading.as_str()), Some(body.as_str()));
    let entry = gtk4::Entry::builder()
        .placeholder_text("https://tablepro.example.com")
        .input_purpose(gtk4::InputPurpose::Url)
        .activates_default(true)
        .build();
    entry.update_property(&[gtk4::accessible::Property::Label(&gettext("Server address"))]);
    dialog.set_extra_child(Some(&entry));
    let (cancel, proceed) = (gettext("_Cancel"), gettext("C_ontinue"));
    dialog.add_responses(&[(CANCEL, cancel.as_str()), (CONTINUE, proceed.as_str())]);
    dialog.set_response_appearance(CONTINUE, adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some(CONTINUE));
    dialog.set_close_response(CANCEL);
    dialog.set_response_enabled(CONTINUE, false);
    let gate = dialog.downgrade();
    entry.connect_changed(move |entry| {
        if let Some(dialog) = gate.upgrade() {
            dialog.set_response_enabled(CONTINUE, company_server_address(&entry.text()).is_some());
        }
    });
    dialog.connect_response(None, move |_, response| {
        if response == CONTINUE
            && let Some(origin) = company_server_address(&entry.text())
        {
            chosen(Some(origin));
        }
    });
    dialog.present(Some(parent));
}

// A company server's license, once this app verified it (core ADR 0044, Licenses).
pub(crate) fn license_subtitle(license: &License, now: DateTime<Utc>) -> String {
    match (license.state(now), license.expires_at()) {
        (LicenseState::Active, Some(until)) => {
            gettext_f("Valid until {date}", &[("date", &super::account_view::day(until))])
        }
        (LicenseState::Active, None) => gettext("Verified"),
        (LicenseState::Grace { ends_at }, _) => gettext_f(
            "Expired. Everything works until {date}",
            &[("date", &super::account_view::day(ends_at))],
        ),
        (LicenseState::Lapsed, _) => gettext("Expired"),
    }
}

pub(crate) fn policy_refused_row() -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(gettext("Organization Policy Unreadable"))
        .subtitle(gettext(
            "Your organization’s policy for TablePro could not be read, so TablePro signs in nowhere until an administrator fixes it.",
        ))
        .build();
    row.add_prefix(&gtk4::Image::from_icon_name("dialog-warning-symbolic"));
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server(is_production: bool, is_managed: bool, others_allowed: bool) -> ServerInfo {
        ServerInfo {
            api_origin: "https://tablepro.example.com".to_owned(),
            account_origin: None,
            host: "tablepro.example.com".to_owned(),
            is_production,
            is_company: !is_production && (is_managed || others_allowed),
            is_managed,
            others_allowed,
        }
    }

    #[test]
    fn an_address_becomes_an_https_origin_and_anything_else_is_refused() {
        let cases = [
            ("tablepro.example.com", Some("https://tablepro.example.com")),
            ("  https://TablePro.Example.com/ ", Some("https://tablepro.example.com")),
            (
                "https://tablepro.example.com:8443",
                Some("https://tablepro.example.com:8443"),
            ),
            ("http://localhost:5284", Some("http://localhost:5284")),
            ("http://api.localhost:5284", Some("http://api.localhost:5284")),
            ("http://127.0.0.1:5284", Some("http://127.0.0.1:5284")),
            ("http://tablepro.example.com", None),
            ("https://tablepro.example.com/v2", None),
            ("https://tablepro.example.com/?a=b", None),
            ("https://ada@tablepro.example.com", None),
            ("ftp://tablepro.example.com", None),
            ("table pro.example.com", None),
            ("", None),
        ];
        for (text, origin) in cases {
            assert_eq!(company_server_address(text).as_deref(), origin, "{text:?}");
        }
    }

    #[test]
    fn signed_out_on_tablepro_app_a_company_server_is_offered_and_on_one_tablepro_app_is() {
        assert_eq!(
            server_choice(&server(true, false, true), true),
            ServerChoice::UseCompanyServer
        );
        assert_eq!(server_choice(&server(true, false, true), false), ServerChoice::None);
        assert_eq!(
            server_choice(&server(false, false, true), true),
            ServerChoice::UseTableProServer {
                host: "tablepro.example.com".to_owned()
            }
        );
        assert_eq!(
            server_choice(&server(false, true, true), true),
            ServerChoice::UseTableProServer {
                host: "tablepro.example.com".to_owned()
            }
        );
    }

    #[test]
    fn a_server_the_organization_holds_the_app_to_offers_no_other() {
        let held = server(false, true, false);
        for signed_out in [true, false] {
            assert_eq!(
                server_choice(&held, signed_out),
                ServerChoice::Managed {
                    host: "tablepro.example.com".to_owned()
                }
            );
        }
        assert_eq!(server_choice(&server(true, true, false), true), ServerChoice::None);
    }

    // None would clear the person's pick, which lands on the organization's server again when one is set.
    #[gtk4::test]
    fn use_tablepro_s_server_instead_names_tablepro_app() {
        let picked = Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen = picked.clone();
        let choice = ServerChoice::UseTableProServer {
            host: "tablepro.example.com".to_owned(),
        };
        let row = choice_row(&choice, true, Rc::new(move |origin| seen.borrow_mut().push(origin))).unwrap();
        let button = crate::test_support::descendants(&row)
            .into_iter()
            .find_map(|widget| widget.downcast::<gtk4::Button>().ok())
            .unwrap();

        button.emit_clicked();

        assert_eq!(*picked.borrow(), [Some("https://api.tablepro.app".to_owned())]);
    }

    #[test]
    fn a_development_stack_offers_no_other_server_and_keeps_tablepro_apps_words() {
        let fixed = server(false, false, false);
        assert_eq!(server_choice(&fixed, true), ServerChoice::None);
        assert_eq!(sign_in_title(&fixed), "Sign In to TablePro");
        assert_eq!(
            sign_in_title(&server(false, true, false)),
            "Sign In to tablepro.example.com"
        );
    }
}

use gtk4::gio::prelude::MenuModelExt;
use gtk4::prelude::ToVariant;
use gtk4::{gio, glib};
use tablepro_core::ddl::DatabaseNoun;
use tablepro_session::SessionKey;

use super::sidebar_affordances::SidebarAffordances;

/// The window actions the tree's connection rows reach, each with the
/// session's key as its target.
pub(super) const SHOW_SESSION: &str = "win.show-session";
const NEW_QUERY_IN: &str = "win.new-query-in";
const REFRESH_IN: &str = "win.refresh-in";
const OPEN_DATABASE_IN: &str = "win.open-database-in";
const OPEN_DATABASE: &str = "win.open-database";
pub(super) const SHOW_SYSTEM_DATABASES: &str = "tree.show-system-databases";
const NEW_TABLE_IN: &str = "win.new-table-in";
const NEW_DATABASE_IN: &str = "win.new-database-in";
const NEW_SCHEMA_IN: &str = "win.new-schema-in";
const DROP_DATABASE_IN: &str = "win.drop-database-in";
pub(super) const DISCONNECT_SESSION: &str = "win.disconnect-session";
const STOP_CONNECTING: &str = "win.stop-connecting";
pub(super) const SHOW_CONNECT_FAILURE: &str = "win.show-connect-failure";
// Present only while the terminal module is on.
const OPEN_CLI_IN: &str = "win.open-cli-in";
const FORGET_CONNECT_FAILURE: &str = "win.forget-connect-failure";

/// What a connection is doing in the window, which its menu leads with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum InWindow {
    Open,
    Connecting,
    /// Closed, `failed` when its last connect failed, `stored` while a
    /// saved connection names it.
    Closed {
        failed: bool,
        stored: bool,
    },
}

/// What a nested database row is doing, which selects its context menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DatabaseRowState {
    Active,
    Open,
    Opening,
    Closed,
}

/// The connection's menu sections for the window: `(lead, danger)`.
/// `lead` holds the session's own actions while it is open, with New
/// Database… and New Schema… under New where the engine makes both,
/// Stop Connecting while it connects, else Connect for a saved
/// connection and the reason a connect failed. `danger` holds Drop
/// Database… when the row may drop its database, so callers place it
/// beside Delete Connection… in the final section. `client` names the
/// command-line client an open session's terminal would run, when it may
/// run one.
pub(super) fn session_section(
    key: &SessionKey,
    state: InWindow,
    affordances: SidebarAffordances,
    client: Option<&str>,
) -> (gio::Menu, gio::Menu) {
    let target = crate::ui::session_target::to_variant(key);
    let menu = gio::Menu::new();
    let danger = gio::Menu::new();
    let add = |label: String, action: &str| menu.append_item(&item(&label, action, &target));
    match state {
        InWindow::Open => {
            // Q, so New can take N: each of its other letters is Disconnect's or the picker's.
            add(crate::i18n::gettext("New _Query"), NEW_QUERY_IN);
            if let Some(client) = client {
                let open = item(
                    &crate::i18n::gettext_f("Open _in {client}", &[("client", client)]),
                    OPEN_CLI_IN,
                    &crate::ui::session_target::with_client(key, client),
                );
                // The module can turn off while the menu is open.
                open.set_attribute_value("hidden-when", Some(&"action-missing".to_variant()));
                menu.append_item(&open);
            }
            add(crate::i18n::gettext("Re_fresh"), REFRESH_IN);
            if matches!(key, SessionKey::Saved(_)) && affordances.opens_databases {
                add(crate::i18n::gettext("_Open Database…"), OPEN_DATABASE_IN);
            }
            // New Schema… is here too, for a database whose every schema was dropped and so has no schema row.
            append_new_items(&menu, &target, affordances);
            add(crate::i18n::gettext("_Disconnect"), DISCONNECT_SESSION);
            if drops_database(key, affordances) {
                danger.append_item(&item(
                    &crate::i18n::gettext("Drop Data_base…"),
                    DROP_DATABASE_IN,
                    &target,
                ));
            }
        }
        // A connect can wait for a host that never answers.
        InWindow::Connecting => add(crate::i18n::gettext("Stop _Connecting"), STOP_CONNECTING),
        InWindow::Closed { failed, stored } => {
            if stored && let SessionKey::Saved(id) = key {
                menu.append_item(&crate::ui::picker::connect_item(*id));
            }
            if failed {
                add(crate::i18n::gettext("S_how Error"), SHOW_CONNECT_FAILURE);
            }
            // Its row is only the failure's; nothing else removes it.
            if failed && !stored {
                add(crate::i18n::gettext("_Remove"), FORGET_CONNECT_FAILURE);
            }
        }
    }
    (menu, danger)
}

/// Context menu for a database row nested under a connection whose catalog
/// covers one database at a time.
pub(super) fn database_menu(
    key: &SessionKey,
    database: Option<&str>,
    state: DatabaseRowState,
    affordances: SidebarAffordances,
    client: Option<&str>,
) -> gio::Menu {
    let menu = gio::Menu::new();
    match state {
        DatabaseRowState::Active => {
            let target = crate::ui::session_target::to_variant(key);
            let lead = gio::Menu::new();
            lead.append_item(&item(&crate::i18n::gettext("New _Query"), NEW_QUERY_IN, &target));
            lead.append_item(&item(&crate::i18n::gettext("Re_fresh"), REFRESH_IN, &target));
            append_new_items(&lead, &target, affordances);
            menu.append_section(None, &lead);
            menu.append_section(None, &system_databases_section());
        }
        DatabaseRowState::Open => {
            let (lead, danger) = session_section(key, InWindow::Open, affordances, client);
            if lead.n_items() > 0 {
                menu.append_section(None, &lead);
            }
            menu.append_section(None, &system_databases_section());
            if danger.n_items() > 0 {
                menu.append_section(None, &danger);
            }
        }
        DatabaseRowState::Opening | DatabaseRowState::Closed => {
            if state == DatabaseRowState::Closed
                && let Some(database) = database.filter(|name| !name.is_empty())
                && let SessionKey::SavedIn { id, .. } = key
            {
                let open = gio::Menu::new();
                let target = crate::ui::session_target::with_database(&SessionKey::Saved(*id), database);
                open.append_item(&item(&crate::i18n::gettext("_Open"), OPEN_DATABASE, &target));
                menu.append_section(None, &open);
            }
            menu.append_section(None, &system_databases_section());
        }
    }
    menu
}

fn append_new_items(menu: &gio::Menu, target: &glib::Variant, affordances: SidebarAffordances) {
    match (affordances.offers_new_database(), affordances.offers_new_schema()) {
        (true, true) => {
            let new = gio::Menu::new();
            new.append_item(&item(&crate::i18n::gettext("New _Database…"), NEW_DATABASE_IN, target));
            new.append_item(&item(&crate::i18n::gettext("New _Schema…"), NEW_SCHEMA_IN, target));
            menu.append_submenu(Some(&crate::i18n::gettext("_New")), &new);
        }
        (true, false) => {
            let label = match affordances.catalog.database_noun {
                DatabaseNoun::Database => crate::i18n::gettext("_New Database…"),
                DatabaseNoun::Keyspace => crate::i18n::gettext("_New Keyspace…"),
            };
            menu.append_item(&item(&label, NEW_DATABASE_IN, target));
        }
        (false, true) => menu.append_item(&item(&crate::i18n::gettext("New Sc_hema…"), NEW_SCHEMA_IN, target)),
        (false, false) => {}
    }
}

fn system_databases_section() -> gio::Menu {
    let section = gio::Menu::new();
    section.append(
        Some(&crate::i18n::gettext("Show S_ystem Databases")),
        Some(SHOW_SYSTEM_DATABASES),
    );
    section
}

// Empty when the engine makes none of these or the connection is read-only, which hides the Add button.
pub(crate) fn creation_menu(key: &SessionKey, affordances: SidebarAffordances) -> gio::Menu {
    let target = crate::ui::session_target::to_variant(key);
    let objects = gio::Menu::new();
    if affordances.offers_new_table() {
        objects.append_item(&item(&crate::i18n::gettext("New _Table…"), NEW_TABLE_IN, &target));
    }
    let containers = gio::Menu::new();
    if affordances.offers_new_schema() {
        containers.append_item(&item(&crate::i18n::gettext("New _Schema…"), NEW_SCHEMA_IN, &target));
    }
    if affordances.offers_new_database() {
        let label = match affordances.catalog.database_noun {
            DatabaseNoun::Database => crate::i18n::gettext("New _Database…"),
            DatabaseNoun::Keyspace => crate::i18n::gettext("New _Keyspace…"),
        };
        containers.append_item(&item(&label, NEW_DATABASE_IN, &target));
    }
    let menu = gio::Menu::new();
    for section in [objects, containers] {
        if section.n_items() > 0 {
            menu.append_section(None, &section);
        }
    }
    menu
}

/// Whether the row of an open session offers Drop Database…. Only
/// engines whose connection holds one database open another beside it,
/// and a file holds no other.
fn drops_database(key: &SessionKey, affordances: SidebarAffordances) -> bool {
    let row = match key {
        SessionKey::Saved(_) => affordances.opens_databases,
        SessionKey::SavedIn { .. } => affordances.own_database_droppable,
        SessionKey::File(_) => false,
    };
    row && affordances.offers_drop_database()
}

fn item(label: &str, action: &str, target: &glib::Variant) -> gio::MenuItem {
    let item = gio::MenuItem::new(Some(label), None);
    item.set_action_and_target_value(Some(action), Some(target));
    item
}

#[cfg(test)]
mod tests {
    use gtk4::prelude::*;
    use tablepro_core::ddl::CatalogCapabilities;
    use tablepro_storage::{ConnectionList, ConnectionTag, SavedConnection};
    use uuid::Uuid;

    use super::*;
    use crate::services::library_outline::{LibraryOutline, LibrarySection};
    use crate::test_support::{assert_access_keys, menu_pages};

    /// An engine that holds one database per connection and makes and
    /// drops them, as PostgreSQL does.
    fn databases() -> SidebarAffordances {
        SidebarAffordances {
            opens_databases: true,
            own_database_droppable: true,
            catalog: CatalogCapabilities {
                create_database: true,
                drop_database: true,
                create_schema: true,
                ..CatalogCapabilities::default()
            },
            ..SidebarAffordances::default()
        }
    }

    fn keyspaces() -> SidebarAffordances {
        let mut affordances = databases();
        affordances.opens_databases = false;
        affordances.lists_databases = true;
        affordances.catalog.database_noun = DatabaseNoun::Keyspace;
        affordances
    }

    /// Each item's action and target, sections and submenus flattened.
    fn items(menu: &gio::MenuModel) -> Vec<(String, Option<String>)> {
        let mut found = Vec::new();
        for index in 0..menu.n_items() {
            if let Some(action) = menu
                .item_attribute_value(index, "action", None)
                .and_then(|value| value.get::<String>())
            {
                let target = menu
                    .item_attribute_value(index, "target", None)
                    .and_then(|value| value.get::<String>());
                found.push((action, target));
            }
            for link in ["section", "submenu"] {
                if let Some(linked) = menu.item_link(index, link) {
                    found.extend(items(&linked));
                }
            }
        }
        found
    }

    fn full_menu(
        key: &SessionKey,
        state: InWindow,
        affordances: SidebarAffordances,
        client: Option<&str>,
    ) -> gio::Menu {
        let (lead, danger) = session_section(key, state, affordances, client);
        let menu = gio::Menu::new();
        if lead.n_items() > 0 {
            menu.append_section(None, &lead);
        }
        if danger.n_items() > 0 {
            menu.append_section(None, &danger);
        }
        menu
    }

    fn actions(menu: &gio::Menu) -> Vec<String> {
        items(menu.upcast_ref()).into_iter().map(|(action, _)| action).collect()
    }

    #[test]
    fn a_connection_that_makes_schemas_offers_one_without_a_schema_row() {
        let key = SessionKey::Saved(Uuid::new_v4());
        let schemas = SidebarAffordances {
            catalog: CatalogCapabilities {
                create_schema: true,
                ..CatalogCapabilities::default()
            },
            ..SidebarAffordances::default()
        };
        let read_only = SidebarAffordances {
            read_only: true,
            ..schemas
        };

        assert!(actions(&full_menu(&key, InWindow::Open, schemas, None)).contains(&NEW_SCHEMA_IN.to_owned()));
        assert!(!actions(&full_menu(&key, InWindow::Open, read_only, None)).contains(&NEW_SCHEMA_IN.to_owned()));
    }

    #[test]
    fn new_database_and_new_schema_are_grouped_under_a_new_submenu() {
        let key = SessionKey::Saved(Uuid::new_v4());
        let (lead, _) = session_section(&key, InWindow::Open, databases(), None);
        let submenu = (0..lead.n_items())
            .find(|position| {
                lead.item_attribute_value(*position, "label", None)
                    .and_then(|value| value.get::<String>())
                    .as_deref()
                    == Some("_New")
            })
            .and_then(|position| lead.item_link(position, gio::MENU_LINK_SUBMENU))
            .expect("the _New submenu");

        assert_eq!(
            items(&submenu).into_iter().map(|(a, _)| a).collect::<Vec<_>>(),
            [NEW_DATABASE_IN, NEW_SCHEMA_IN]
        );
    }

    #[test]
    fn an_engine_that_makes_only_one_of_them_offers_it_without_a_submenu() {
        let key = SessionKey::Saved(Uuid::new_v4());
        let mut without_schemas = databases();
        without_schemas.catalog.create_schema = false;

        for (affordances, label) in [(without_schemas, "_New Database…"), (keyspaces(), "_New Keyspace…")] {
            let (lead, _) = session_section(&key, InWindow::Open, affordances, None);
            let pages = menu_pages(&lead);
            assert_eq!(pages.len(), 1, "a submenu for one item");
            assert!(pages[0].labels.contains(&label.to_owned()), "{:?}", pages[0].labels);
        }
    }

    #[test]
    fn every_state_keeps_the_access_keys_of_the_connections_menu_apart() {
        let id = Uuid::new_v4();
        let key = SessionKey::Saved(id);
        let outline = LibraryOutline::new(&ConnectionList::new(
            Vec::<SavedConnection>::new(),
            Vec::<ConnectionTag>::new(),
        ));
        let stored = [
            InWindow::Open,
            InWindow::Connecting,
            InWindow::Closed {
                failed: true,
                stored: true,
            },
        ];

        for affordances in [databases(), keyspaces()] {
            for state in stored {
                let (lead, danger) = session_section(&key, state, affordances, Some("psql"));
                let extra_danger = (danger.n_items() > 0).then_some(&danger);
                let menu = crate::ui::picker::connection_menu_with(
                    &lead,
                    extra_danger,
                    id,
                    LibrarySection::Tree,
                    &outline,
                    &[],
                );
                assert_access_keys(&menu);
                // The most the HIG gives one menu.
                let entries = &menu_pages(&menu)[0].labels;
                assert!(entries.len() <= 12, "{state:?}: {entries:?}");
            }
        }
        // No saved connection names this one, so the session sections are the menu.
        assert_access_keys(&full_menu(
            &key,
            InWindow::Closed {
                failed: true,
                stored: false,
            },
            databases(),
            None,
        ));
        let beside = SessionKey::SavedIn {
            id,
            database: "shop".to_owned(),
        };
        assert_access_keys(&full_menu(&beside, InWindow::Open, databases(), Some("redis-cli")));
    }

    #[test]
    fn an_open_session_offers_its_own_client_by_name() {
        let key = SessionKey::Saved(Uuid::new_v4());
        let (menu, _) = session_section(&key, InWindow::Open, databases(), Some("psql"));
        let position = (0..menu.n_items())
            .find(|position| {
                menu.item_attribute_value(*position, "action", None)
                    .and_then(|value| value.get::<String>())
                    .as_deref()
                    == Some(OPEN_CLI_IN)
            })
            .expect("Open in psql");
        let text = |attribute: &str| {
            menu.item_attribute_value(position, attribute, None)
                .and_then(|value| value.get::<String>())
        };

        assert_eq!(text("label").as_deref(), Some("Open _in psql"));
        let target = menu
            .item_attribute_value(position, "target", None)
            .and_then(|value| crate::ui::session_target::client_from_variant(&value));
        assert_eq!(target, Some((key.clone(), "psql".to_owned())), "the client it names");
        assert_eq!(text("hidden-when").as_deref(), Some("action-missing"));
        assert!(!actions(&full_menu(&key, InWindow::Open, databases(), None)).contains(&OPEN_CLI_IN.to_owned()));
        assert!(
            !actions(&full_menu(&key, InWindow::Connecting, databases(), Some("psql")))
                .contains(&OPEN_CLI_IN.to_owned()),
            "a session still connecting"
        );
    }

    #[test]
    fn a_new_database_is_offered_where_the_engine_makes_one_and_writes_are_allowed() {
        let key = SessionKey::Saved(Uuid::new_v4());
        let read_only = SidebarAffordances {
            read_only: true,
            ..databases()
        };
        let cannot = SidebarAffordances {
            catalog: CatalogCapabilities::default(),
            ..databases()
        };

        let offered = actions(&full_menu(&key, InWindow::Open, databases(), None));
        let target = items(full_menu(&key, InWindow::Open, databases(), None).upcast_ref())
            .into_iter()
            .find(|(action, _)| action == NEW_DATABASE_IN)
            .and_then(|(_, target)| target);

        assert!(offered.contains(&NEW_DATABASE_IN.to_owned()), "{offered:?}");
        assert_eq!(target, crate::ui::session_target::to_variant(&key).get::<String>());
        for affordances in [read_only, cannot] {
            let offered = actions(&full_menu(&key, InWindow::Open, affordances, None));
            assert!(!offered.contains(&NEW_DATABASE_IN.to_owned()), "{offered:?}");
            assert!(!offered.contains(&DROP_DATABASE_IN.to_owned()), "{offered:?}");
        }
        assert!(
            !actions(&full_menu(&key, InWindow::Connecting, databases(), None)).contains(&NEW_DATABASE_IN.to_owned()),
            "a session still connecting"
        );
    }

    #[test]
    fn a_database_is_dropped_from_its_connections_row_or_its_own_beside_it() {
        let id = Uuid::new_v4();
        let own = SessionKey::Saved(id);
        let beside = SessionKey::SavedIn {
            id,
            database: "shop".to_owned(),
        };
        let kept = SidebarAffordances {
            own_database_droppable: false,
            ..databases()
        };
        let drops = |key: &SessionKey, affordances| {
            let (lead, danger) = session_section(key, InWindow::Open, affordances, None);
            assert!(
                !actions(&lead).contains(&DROP_DATABASE_IN.to_owned()),
                "Drop Database belongs in the danger section"
            );
            items(danger.upcast_ref())
                .into_iter()
                .find(|(action, _)| action == DROP_DATABASE_IN)
                .map(|(_, target)| target)
        };

        assert_eq!(
            drops(&own, databases()),
            Some(crate::ui::session_target::to_variant(&own).get::<String>())
        );
        assert_eq!(
            drops(&beside, databases()),
            Some(crate::ui::session_target::to_variant(&beside).get::<String>())
        );
        assert_eq!(drops(&beside, kept), None, "a database the server keeps for itself");
        assert_eq!(
            drops(&own, keyspaces()),
            None,
            "a keyspace is dropped from its own row in the tree"
        );
        assert_eq!(
            drops(&SessionKey::File("file:///srv/shop.duckdb".to_owned()), databases()),
            None
        );
        assert_eq!(
            actions(&full_menu(&beside, InWindow::Open, databases(), None)),
            [
                NEW_QUERY_IN,
                REFRESH_IN,
                NEW_DATABASE_IN,
                NEW_SCHEMA_IN,
                DISCONNECT_SESSION,
                DROP_DATABASE_IN
            ]
        );
    }

    #[test]
    fn database_menus_keep_access_keys_apart_across_states() {
        let id = Uuid::new_v4();
        let own = SessionKey::Saved(id);
        let sibling = SessionKey::SavedIn {
            id,
            database: "analytics".to_owned(),
        };

        let active = database_menu(&own, Some("app"), DatabaseRowState::Active, databases(), None);
        assert_access_keys(&active);
        assert_eq!(
            actions(&active),
            [
                NEW_QUERY_IN,
                REFRESH_IN,
                NEW_DATABASE_IN,
                NEW_SCHEMA_IN,
                SHOW_SYSTEM_DATABASES
            ]
        );

        let open = database_menu(
            &sibling,
            Some("analytics"),
            DatabaseRowState::Open,
            databases(),
            Some("psql"),
        );
        assert_access_keys(&open);
        assert!(actions(&open).contains(&DISCONNECT_SESSION.to_owned()));
        assert!(actions(&open).contains(&DROP_DATABASE_IN.to_owned()));
        assert!(actions(&open).contains(&SHOW_SYSTEM_DATABASES.to_owned()));

        let closed = database_menu(&sibling, Some("analytics"), DatabaseRowState::Closed, databases(), None);
        assert_access_keys(&closed);
        assert_eq!(actions(&closed), [OPEN_DATABASE, SHOW_SYSTEM_DATABASES]);

        let opening = database_menu(
            &sibling,
            Some("analytics"),
            DatabaseRowState::Opening,
            databases(),
            None,
        );
        assert_access_keys(&opening);
        assert_eq!(actions(&opening), [SHOW_SYSTEM_DATABASES]);
    }
}

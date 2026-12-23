use gtk4::prelude::*;
use gtk4::{gio, glib};
use tablepro_storage::{ConnectionColor, ConnectionTag};
use uuid::Uuid;

use crate::services::library_outline::{LibraryItem, LibraryOutline, LibrarySection};
use crate::ui::connection_appearance::color_menu_label;
use crate::ui::menu_label;

pub(super) const PICKER: &str = "picker";
pub(super) const CONNECT: &str = "connect";
pub(super) const EDIT: &str = "edit";
pub(super) const DELETE: &str = "delete";
pub(super) const DUPLICATE: &str = "duplicate";
pub(super) const NEW_GROUP: &str = "new-group";
pub(super) const NEW_GROUP_FOR: &str = "new-group-for";
pub(super) const RENAME_GROUP: &str = "rename-group";
pub(super) const DELETE_GROUP: &str = "delete-group";
pub(super) const CHANGE_LIBRARY: &str = "change-library";
pub(super) const SET_FAVOURITE: &str = "set-favourite";
pub(super) const SET_COLOR: &str = "set-color";
pub(super) const MOVE_TO_GROUP: &str = "move-to-group";
pub(super) const CONNECTION_TO_PROJECT: &str = "connection-to-project";
pub(super) const GROUP_TO_PROJECT: &str = "group-to-project";
pub(super) const NEW_TAG: &str = "new-tag";
pub(super) const SET_TAG: &str = "set-tag";
/// The window's, since the picker's primary menu offers it too.
pub(crate) const MANAGE_TAGS: &str = "win.manage-tags";

/// The row's own actions: its menu, and the colour and group radios,
/// whose state is that row's connection.
pub(super) const ROW: &str = "picker-row";
pub(super) const ROW_MENU: &str = "menu";
pub(super) const ROW_COLOR: &str = "color";
pub(super) const ROW_GROUP: &str = "group";
pub(super) const ROW_MOVE_UP: &str = "move-up";
pub(super) const ROW_MOVE_DOWN: &str = "move-down";
pub(super) const ROW_PARENT: &str = "parent";

/// The radio state standing for "no colour" or "no group". An empty
/// string rather than a missing state, because the action's parameter
/// type is a string and a radio group needs every entry to carry one.
pub(super) const NONE: &str = "";

/// The row's check action for one tag.
pub(super) fn tag_action(tag: Uuid) -> String {
    format!("tag-{tag}")
}

/// The action that connects to the saved connection `id`, and its target.
pub(crate) fn connect_action(id: Uuid) -> (String, glib::Variant) {
    (format!("{PICKER}.{CONNECT}"), id.to_string().to_variant())
}

/// The Connect item of the connection `id`'s menu.
pub(crate) fn connect_item(id: Uuid) -> gio::MenuItem {
    item(
        &crate::i18n::gettext("_Connect"),
        PICKER,
        CONNECT,
        &id.to_string().to_variant(),
    )
}

// Every item names the connection by id, so the menu acts on the row it opened on whatever the list does meanwhile.
pub(crate) fn connection_menu(
    id: Uuid,
    section: LibrarySection,
    outline: &LibraryOutline,
    tags: &[ConnectionTag],
) -> gio::Menu {
    let open = gio::Menu::new();
    open.append_item(&connect_item(id));
    connection_menu_with(&open, None, id, section, outline, tags)
}

pub(crate) fn connection_menu_with(
    lead: &gio::Menu,
    extra_danger: Option<&gio::Menu>,
    id: Uuid,
    section: LibrarySection,
    outline: &LibraryOutline,
    tags: &[ConnectionTag],
) -> gio::Menu {
    let target = id.to_string().to_variant();
    let menu = gio::Menu::new();
    menu.append_section(None, lead);
    let change = gio::Menu::new();
    change.append_item(&item(&crate::i18n::gettext("_Edit…"), PICKER, EDIT, &target));
    change.append_item(&item(&crate::i18n::gettext("D_uplicate"), PICKER, DUPLICATE, &target));
    menu.append_section(None, &change);
    let file = gio::Menu::new();
    file.append_item(&favourite_item(id, outline.favourites().contains(&id)));
    file.append_submenu(
        Some(&crate::i18n::gettext("O_rganize")),
        &organize_menu(id, section, outline, tags),
    );
    menu.append_section(None, &file);
    let danger = gio::Menu::new();
    if let Some(extra) = extra_danger {
        for position in 0..extra.n_items() {
            danger.append_item(&gio::MenuItem::from_model(extra, position));
        }
    }
    // Keep `t` so this never clashes with Connect (`c`) or Disconnect (`d`).
    danger.append_item(&item(
        &crate::i18n::gettext("Dele_te Connection…"),
        PICKER,
        DELETE,
        &target,
    ));
    menu.append_section(None, &danger);
    menu
}

/// Where the connection sits in the library and how it is marked, in
/// headed sections of one page: the HIG keeps a submenu out of a submenu.
/// The moves lead, since the lists under them grow with the library.
fn organize_menu(id: Uuid, section: LibrarySection, outline: &LibraryOutline, tags: &[ConnectionTag]) -> gio::Menu {
    let target = id.to_string().to_variant();
    let menu = gio::Menu::new();
    // Recent is ordered by the last connect, which a move cannot change.
    if section != LibrarySection::Recent {
        menu.append_section(None, &order_section());
    }
    menu.append_section(Some(&crate::i18n::gettext("Color")), &color_menu());
    let mut tags_heading = Some(crate::i18n::gettext("Tags"));
    for section in tag_sections(&target, tags) {
        menu.append_section(tags_heading.take().as_deref(), &section);
    }
    let mut group_heading = Some(crate::i18n::gettext("Move to Group"));
    for section in group_sections(&target, outline) {
        menu.append_section(group_heading.take().as_deref(), &section);
    }
    if let Some(projects) = project_section(LibraryItem::Connection(id), outline) {
        menu.append_section(Some(&crate::i18n::gettext("Move to Project")), &projects);
    }
    menu
}

pub(super) fn item(label: &str, group: &str, action: &str, target: &glib::Variant) -> gio::MenuItem {
    let item = gio::MenuItem::new(Some(label), None);
    item.set_action_and_target_value(Some(&format!("{group}.{action}")), Some(target));
    item
}

// One item whose label says what it will do, as a check item would not.
fn favourite_item(id: Uuid, favourite: bool) -> gio::MenuItem {
    let label = if favourite {
        crate::i18n::gettext("Remove from F_avorites")
    } else {
        crate::i18n::gettext("_Add to Favorites")
    };
    item(
        &label,
        PICKER,
        SET_FAVOURITE,
        &(id.to_string(), !favourite).to_variant(),
    )
}

pub(super) fn order_section() -> gio::Menu {
    let order = gio::Menu::new();
    order.append(
        Some(&crate::i18n::gettext("Mo_ve Up")),
        Some(&format!("{ROW}.{ROW_MOVE_UP}")),
    );
    order.append(
        Some(&crate::i18n::gettext("Move Do_wn")),
        Some(&format!("{ROW}.{ROW_MOVE_DOWN}")),
    );
    order
}

/// The colour choices, as a radio group. "No Color" leads because it
/// is the state every connection starts in.
fn color_menu() -> gio::Menu {
    let menu = gio::Menu::new();
    menu.append_item(&item(
        &crate::i18n::gettext("_No Color"),
        ROW,
        ROW_COLOR,
        &NONE.to_variant(),
    ));
    for color in ConnectionColor::ALL {
        menu.append_item(&item(
            &color_menu_label(color),
            ROW,
            ROW_COLOR,
            &color.id().to_variant(),
        ));
    }
    menu
}

// Each group by its path, so two groups of one name in different places read apart.
fn group_sections(target: &glib::Variant, outline: &LibraryOutline) -> [gio::Menu; 2] {
    let groups = gio::Menu::new();
    groups.append_item(&item(
        &crate::i18n::gettext("No Gro_up"),
        ROW,
        ROW_GROUP,
        &NONE.to_variant(),
    ));
    for (id, label, _) in outline.groups() {
        groups.append_item(&item(&menu_label(&label), ROW, ROW_GROUP, &id.to_string().to_variant()));
    }
    let new = gio::Menu::new();
    new.append_item(&item(
        &crate::i18n::gettext("N_ew Group…"),
        PICKER,
        NEW_GROUP_FOR,
        target,
    ));
    [groups, new]
}

// `None` with no project to move to, and for a connection or a subgroup whose group decides its project.
pub(super) fn project_section(moved: LibraryItem, outline: &LibraryOutline) -> Option<gio::Menu> {
    if outline.parent_of(moved) != Some(None) {
        return None;
    }
    let projects = outline.list().projects_in_order();
    if projects.is_empty() {
        return None;
    }
    let (action, id) = match moved {
        LibraryItem::Connection(id) => (CONNECTION_TO_PROJECT, id),
        LibraryItem::Group(id) => (GROUP_TO_PROJECT, id),
    };
    let to = |project: &str| (id.to_string(), project.to_owned()).to_variant();
    let menu = gio::Menu::new();
    menu.append_item(&item(&crate::i18n::gettext("No Proje_ct"), PICKER, action, &to(NONE)));
    for project in projects {
        menu.append_item(&item(
            &menu_label(project.name.as_str()),
            PICKER,
            action,
            &to(&project.id.to_string()),
        ));
    }
    Some(menu)
}

/// Every tag as a check item ticked at the ones the connection has,
/// then a way to make one and to change them all.
fn tag_sections(target: &glib::Variant, tags: &[ConnectionTag]) -> Vec<gio::Menu> {
    let mut sections = Vec::new();
    if !tags.is_empty() {
        let existing = gio::Menu::new();
        for tag in tags {
            existing.append_item(&gio::MenuItem::new(
                Some(&menu_label(&tag.name.shown())),
                Some(&format!("{ROW}.{}", tag_action(tag.id))),
            ));
        }
        sections.push(existing);
    }
    let change = gio::Menu::new();
    change.append_item(&item(&crate::i18n::gettext("New T_ag…"), PICKER, NEW_TAG, target));
    change.append_item(&gio::MenuItem::new(
        Some(&crate::i18n::gettext("_Manage Tags…")),
        Some(MANAGE_TAGS),
    ));
    sections.push(change);
    sections
}

#[cfg(test)]
pub(super) mod tests {
    use tablepro_storage::{
        ConnectionGroup, ConnectionGroupName, ConnectionList, ConnectionProject, ConnectionProjectName, SavedConnection,
    };

    use super::*;
    use crate::test_support::{access_key_problems, assert_access_keys, menu_pages};

    /// Each item's label, action and target, in order, sections and
    /// submenus flattened.
    pub(in crate::ui::picker) fn items(menu: &gio::MenuModel) -> Vec<(String, Option<String>, Option<glib::Variant>)> {
        let mut found = Vec::new();
        for index in 0..menu.n_items() {
            if let Some(label) = menu
                .item_attribute_value(index, "label", None)
                .and_then(|value| value.get::<String>())
            {
                let action = menu
                    .item_attribute_value(index, "action", None)
                    .and_then(|value| value.get::<String>());
                found.push((label, action, menu.item_attribute_value(index, "target", None)));
            }
            for link in ["section", "submenu"] {
                if let Some(linked) = menu.item_link(index, link) {
                    found.extend(items(&linked));
                }
            }
        }
        found
    }

    pub(in crate::ui::picker) fn labels(menu: &gio::Menu) -> Vec<String> {
        items(menu.upcast_ref()).into_iter().map(|(label, ..)| label).collect()
    }

    pub(in crate::ui::picker) fn saved(group: Option<Uuid>) -> SavedConnection {
        SavedConnection {
            group_id: group,
            ..crate::ui::session_window::tests::saved_connection(std::path::Path::new("app.db"))
        }
    }

    pub(in crate::ui::picker) fn group(name: &str, parent: Option<Uuid>) -> ConnectionGroup {
        ConnectionGroup::new(ConnectionGroupName::new(name).expect("a group name"), parent)
    }

    pub(in crate::ui::picker) fn outline(
        connections: Vec<SavedConnection>,
        groups: Vec<ConnectionGroup>,
        favourites: Vec<Uuid>,
    ) -> LibraryOutline {
        LibraryOutline::new(
            &ConnectionList::new(connections, Vec::<ConnectionTag>::new())
                .with_groups(groups)
                .with_favorites(favourites),
        )
    }

    fn empty() -> LibraryOutline {
        outline(Vec::new(), Vec::new(), Vec::new())
    }

    fn target_string(target: Option<&glib::Variant>) -> Option<String> {
        target.and_then(|target| target.get::<String>())
    }

    #[test]
    fn connect_leads_and_delete_closes_the_menu() {
        let id = Uuid::new_v4();

        let found = items(connection_menu(id, LibrarySection::Tree, &empty(), &[]).upcast_ref());

        let first = found.first().expect("an item");
        assert_eq!(first.0, "_Connect");
        assert_eq!(first.1.as_deref(), Some("picker.connect"));
        let last = found.last().expect("an item");
        assert_eq!(last.0, "Dele_te Connection…");
        assert_eq!(last.1.as_deref(), Some("picker.delete"));
        for (label, action, target) in &found {
            if action.as_deref().is_some_and(|action| action.starts_with("picker.")) {
                // Set Favourite carries the state it sets beside the id.
                let named = target_string(target.as_ref()).or_else(|| {
                    target
                        .as_ref()
                        .and_then(|target| target.get::<(String, bool)>())
                        .map(|(id, _)| id)
                });
                assert_eq!(
                    named,
                    Some(id.to_string()),
                    "{label} does not name the row's connection"
                );
            }
        }
    }

    #[test]
    fn every_item_has_an_access_key_of_its_own() {
        let saved = saved(None);
        let favourite = outline(vec![saved.clone()], Vec::new(), vec![saved.id]);
        let plain = outline(vec![saved.clone()], Vec::new(), Vec::new());

        for (section, outline) in [
            (LibrarySection::Tree, &plain),
            (LibrarySection::Tree, &favourite),
            (LibrarySection::Favourites, &favourite),
            (LibrarySection::Recent, &plain),
        ] {
            assert_access_keys(&connection_menu(saved.id, section, outline, &[]));
        }
    }

    #[test]
    fn the_menu_reads_connect_edit_duplicate_favourite_organize_delete() {
        let menu = connection_menu(Uuid::new_v4(), LibrarySection::Tree, &empty(), &[]);

        let pages = menu_pages(&menu);

        let read: Vec<Vec<&str>> = pages
            .iter()
            .map(|page| page.labels.iter().map(String::as_str).collect())
            .collect();
        let [top, organize] = read.as_slice() else {
            panic!("Organize opens a submenu of its own: {read:?}");
        };
        assert_eq!(
            top[..],
            [
                "_Connect",
                "_Edit…",
                "D_uplicate",
                "_Add to Favorites",
                "O_rganize",
                "Dele_te Connection…"
            ]
        );
        assert_eq!(organize[..4], ["O_rganize", "Mo_ve Up", "Move Do_wn", "_No Color"]);
        assert_eq!(
            organize[organize.len() - 4..],
            ["New T_ag…", "_Manage Tags…", "No Gro_up", "N_ew Group…"]
        );
    }

    #[test]
    fn organize_heads_each_list_once() {
        let project = ConnectionProject::new(ConnectionProjectName::new("Acme").expect("a project name"));
        let saved = saved(None);
        let outline = LibraryOutline::new(
            &ConnectionList::new(vec![saved.clone()], Vec::<ConnectionTag>::new()).with_projects(vec![project]),
        );
        let tag = ConnectionTag::new(
            tablepro_storage::ConnectionTagName::new("prod").expect("a tag name"),
            ConnectionColor::Red,
        );
        let headings = |tags: &[ConnectionTag]| -> Vec<String> {
            let menu = organize_menu(saved.id, LibrarySection::Tree, &outline, tags);
            (0..menu.n_items())
                .filter_map(|section| menu.item_attribute_value(section, "label", None)?.get::<String>())
                .collect()
        };

        for tags in [&[] as &[ConnectionTag], std::slice::from_ref(&tag)] {
            assert_eq!(headings(tags), ["Color", "Tags", "Move to Group", "Move to Project"]);
        }
        let menu = connection_menu(saved.id, LibrarySection::Tree, &outline, &[]);
        // A project's name is the user's text, so only the app's own items have access keys.
        let problems: Vec<String> = access_key_problems(&menu_pages(&menu))
            .into_iter()
            .filter(|problem| !problem.starts_with("\"Acme\""))
            .collect();
        assert!(problems.is_empty(), "{problems:#?}");
    }

    #[test]
    fn a_lead_section_takes_the_place_of_connect() {
        let id = Uuid::new_v4();
        let lead = gio::Menu::new();
        lead.append(Some("_Disconnect"), Some("win.disconnect-session"));
        let extra_danger = gio::Menu::new();
        extra_danger.append(Some("Drop Data_base…"), Some("win.drop-database-in"));

        let menu = connection_menu_with(&lead, Some(&extra_danger), id, LibrarySection::Tree, &empty(), &[]);
        let labels = labels(&menu);

        assert_eq!(labels.first().map(String::as_str), Some("_Disconnect"));
        assert!(!labels.contains(&"_Connect".to_owned()), "{labels:?}");
        assert_eq!(labels.last().map(String::as_str), Some("Dele_te Connection…"));
        let danger = menu
            .item_link(menu.n_items() - 1, gio::MENU_LINK_SECTION)
            .expect("the final danger section");
        let danger_labels: Vec<String> = items(&danger).into_iter().map(|(label, ..)| label).collect();
        assert_eq!(danger_labels, ["Drop Data_base…", "Dele_te Connection…"]);
        assert_access_keys(&menu);
        let (action, target) = connect_action(id);
        assert_eq!(action, "picker.connect");
        assert_eq!(target.get::<String>(), Some(id.to_string()));
    }

    #[test]
    fn move_to_group_offers_every_group_by_its_path_in_walk_order() {
        let archive = group("Archive", None);
        let work = group("Work", None);
        let staging = group("Staging", Some(work.id));
        let empty = group("Empty", None);
        let saved = saved(Some(staging.id));
        let outline = outline(
            vec![saved.clone()],
            vec![archive.clone(), work.clone(), staging.clone(), empty.clone()],
            Vec::new(),
        );

        let found = items(connection_menu(saved.id, LibrarySection::Tree, &outline, &[]).upcast_ref());

        let picks: Vec<(String, Option<String>)> = found
            .iter()
            .filter(|(_, action, _)| action.as_deref() == Some("picker-row.group"))
            .map(|(label, _, target)| (label.clone(), target_string(target.as_ref())))
            .collect();
        let mut expected = vec![("No Gro_up".to_owned(), Some(NONE.to_owned()))];
        expected.extend(
            outline
                .groups()
                .into_iter()
                .map(|(id, label, _)| (label, Some(id.to_string()))),
        );
        assert_eq!(picks, expected);
        for shown in [&archive, &work, &staging, &empty] {
            assert!(
                picks.iter().any(|(_, target)| *target == Some(shown.id.to_string())),
                "{} is missing: {picks:?}",
                shown.name.as_str()
            );
        }
        assert!(picks.iter().any(|(label, _)| label == "Work / Staging"), "{picks:?}");
        let new = found
            .iter()
            .find(|(label, ..)| label == "N_ew Group…")
            .expect("New Group…");
        assert_eq!(new.1.as_deref(), Some("picker.new-group-for"));
        assert_eq!(target_string(new.2.as_ref()), Some(saved.id.to_string()));
    }

    #[test]
    fn two_groups_with_one_path_stay_two_items() {
        let work = group("Work", None);
        let staging = group("Staging", Some(work.id));
        let lookalike = group("Work / Staging", None);
        let outline = outline(Vec::new(), vec![work, staging.clone(), lookalike.clone()], Vec::new());

        let found = items(connection_menu(Uuid::new_v4(), LibrarySection::Tree, &outline, &[]).upcast_ref());

        let targets: Vec<Option<String>> = found
            .iter()
            .filter(|(label, action, _)| label == "Work / Staging" && action.as_deref() == Some("picker-row.group"))
            .map(|(_, _, target)| target_string(target.as_ref()))
            .collect();
        assert_eq!(targets.len(), 2, "{found:?}");
        assert!(targets.contains(&Some(staging.id.to_string())));
        assert!(targets.contains(&Some(lookalike.id.to_string())));
    }

    #[test]
    fn a_group_name_keeps_its_underscores_in_the_menu() {
        let dev = group("dev_db", None);
        let outline = outline(Vec::new(), vec![dev.clone()], Vec::new());

        let found = items(connection_menu(Uuid::new_v4(), LibrarySection::Tree, &outline, &[]).upcast_ref());

        let item = found
            .iter()
            .find(|(_, _, target)| target_string(target.as_ref()) == Some(dev.id.to_string()))
            .expect("the group's item");
        assert_eq!(item.0, "dev__db");
    }

    #[test]
    fn the_favourite_item_says_what_it_will_do() {
        let saved = saved(None);
        let favourite = |outline: &LibraryOutline| {
            items(connection_menu(saved.id, LibrarySection::Tree, outline, &[]).upcast_ref())
                .into_iter()
                .filter(|(_, action, _)| action.as_deref() == Some("picker.set-favourite"))
                .map(|(label, _, target)| (label, target.and_then(|target| target.get::<(String, bool)>())))
                .collect::<Vec<_>>()
        };

        assert_eq!(
            favourite(&outline(vec![saved.clone()], Vec::new(), Vec::new())),
            [("_Add to Favorites".to_owned(), Some((saved.id.to_string(), true)))]
        );
        assert_eq!(
            favourite(&outline(vec![saved.clone()], Vec::new(), vec![saved.id])),
            [("Remove from F_avorites".to_owned(), Some((saved.id.to_string(), false)))]
        );
    }

    #[test]
    fn a_recent_row_has_no_move_up_or_down() {
        let moves = |section: LibrarySection| {
            items(connection_menu(Uuid::new_v4(), section, &empty(), &[]).upcast_ref())
                .into_iter()
                .filter_map(|(_, action, _)| action)
                .filter(|action| action == "picker-row.move-up" || action == "picker-row.move-down")
                .collect::<Vec<_>>()
        };

        for section in [LibrarySection::Tree, LibrarySection::Favourites] {
            assert_eq!(
                moves(section),
                ["picker-row.move-up", "picker-row.move-down"],
                "{section:?}"
            );
        }
        assert!(moves(LibrarySection::Recent).is_empty());
    }

    #[test]
    fn the_tags_menu_offers_each_tag_then_new_and_manage() {
        let id = Uuid::new_v4();
        let tag = ConnectionTag::new(
            tablepro_storage::ConnectionTagName::new("dev_prod").expect("a tag name"),
            ConnectionColor::Red,
        );

        let found = items(connection_menu(id, LibrarySection::Tree, &empty(), std::slice::from_ref(&tag)).upcast_ref());

        let check = found
            .iter()
            .find(|(label, ..)| label == "dev__prod")
            .expect("the tag's item");
        assert_eq!(check.1.as_deref(), Some(format!("picker-row.tag-{}", tag.id).as_str()));
        assert_eq!(check.2, None, "a check item carries no target");
        let new = found.iter().find(|(label, ..)| label == "New T_ag…").expect("New Tag…");
        assert_eq!(new.1.as_deref(), Some("picker.new-tag"));
        let manage = found
            .iter()
            .find(|(label, ..)| label == "_Manage Tags…")
            .expect("Manage Tags…");
        assert_eq!(manage.1.as_deref(), Some(MANAGE_TAGS));
    }

    #[test]
    fn the_radio_target_tells_no_colour_apart_from_a_colour() {
        let found = items(color_menu().upcast_ref());

        let targets: Vec<String> = found
            .iter()
            .filter_map(|(_, _, target)| target.as_ref().and_then(|target| target.get::<String>()))
            .collect();
        assert_eq!(targets.first().map(String::as_str), Some(NONE));
        assert_eq!(targets.len(), ConnectionColor::ALL.len() + 1);
        assert!(targets.iter().skip(1).all(|id| ConnectionColor::from_id(id).is_some()));
    }
}

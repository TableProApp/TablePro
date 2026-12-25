use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gio, glib};
use libadwaita as adw;
use libadwaita::prelude::*;
use sourceview5::prelude::*;
use tablepro_core::plan::{PlanMetric, PlanRow, QueryPlan, flatten_plan, metrics_for};
use tablepro_linux_platform::AppSettings;

use super::super::results_pane::ResultPage;
use crate::i18n::{gettext, gettext_f};
use crate::ui::clipboard::copy_text;
use crate::ui::icons;

mod row_item_imp {
    use super::*;

    #[derive(Default)]
    pub struct PlanRowItem {
        pub row: RefCell<Option<PlanRow>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for PlanRowItem {
        const NAME: &'static str = "TableProPlanRowItem";
        type Type = super::PlanRowItem;
    }

    impl ObjectImpl for PlanRowItem {}
}

glib::wrapper! {
    struct PlanRowItem(ObjectSubclass<row_item_imp::PlanRowItem>);
}

impl PlanRowItem {
    fn new(row: PlanRow) -> Self {
        let item: Self = glib::Object::new();
        item.imp().row.replace(Some(row));
        item
    }

    fn row(&self) -> Option<PlanRow> {
        self.imp().row.borrow().clone()
    }
}

struct TreeState {
    plan: QueryPlan,
    store: gio::ListStore,
    selection: gtk4::SingleSelection,
    collapsed: RefCell<BTreeSet<Vec<usize>>>,
    metric: Cell<PlanMetric>,
}

impl TreeState {
    fn rebuild(&self) {
        let previous = self
            .selection
            .selected_item()
            .and_downcast::<PlanRowItem>()
            .and_then(|item| item.row().map(|row| row.path));
        let collapsed = self.collapsed.borrow();
        let rows = flatten_plan(&self.plan, self.metric.get(), &collapsed);
        let selected_index = previous
            .as_deref()
            .and_then(|target| rows.iter().position(|row| row.path == target))
            .and_then(|idx| u32::try_from(idx).ok());
        let items: Vec<PlanRowItem> = rows.into_iter().map(PlanRowItem::new).collect();
        self.store.splice(0, self.store.n_items(), &items);
        if let Some(index) = selected_index {
            self.selection.set_selected(index);
        }
    }

    fn toggle_path(&self, path: Vec<usize>) {
        {
            let mut collapsed = self.collapsed.borrow_mut();
            if !collapsed.remove(&path) {
                collapsed.insert(path);
            }
        }
        self.rebuild();
    }
}

/// Build the query plan page with a Tree/Raw toggle, optional metric picker,
/// timing summary, and raw-output copy action.
pub(crate) fn build_plan_page(
    plan: Option<&QueryPlan>,
    raw_text: &str,
    variant_label: &str,
    truncated: bool,
    settings: Option<&Rc<AppSettings>>,
) -> ResultPage {
    let toasts = adw::ToastOverlay::new();
    let root = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .hexpand(true)
        .vexpand(true)
        .build();
    let stack = gtk4::Stack::builder().hexpand(true).vexpand(true).build();
    let metrics = plan.map(metrics_for).unwrap_or_default();
    let has_tree = plan.is_some();

    let (toggle, metric_dropdown, header) = build_header(plan, &metrics, variant_label, raw_text, &toasts);
    root.append(&header);

    if let Some(message) = plan_banner_text(has_tree, truncated) {
        let banner = adw::Banner::new(&message);
        banner.set_use_markup(false);
        banner.set_revealed(true);
        root.append(&banner);
    }

    if let Some(plan) = plan {
        let state = build_tree_state(plan, metrics.first().copied().unwrap_or(PlanMetric::Cost));
        let tree_page = build_tree_page(&state, !metrics.is_empty());
        stack.add_named(&tree_page, Some("tree"));
        wire_metric_dropdown(&metric_dropdown, &metrics, &state);
    }

    let raw_page = build_raw_page(raw_text, settings);
    stack.add_named(&raw_page, Some("raw"));
    wire_view_toggle(&toggle, &stack, &metric_dropdown, has_tree, metrics.len() > 1);

    root.append(&stack);
    toasts.set_child(Some(&root));
    ResultPage::plain(toasts.upcast())
}

fn plan_banner_text(has_tree: bool, truncated: bool) -> Option<String> {
    match (has_tree, truncated) {
        (false, true) => Some(gettext(
            "The query plan exceeded the size limit and could not be parsed. Showing the truncated output.",
        )),
        (true, true) => Some(gettext("The query plan exceeded the size limit and was truncated.")),
        (false, false) => Some(gettext("Could not parse the query plan. Showing raw output.")),
        (true, false) => None,
    }
}

fn build_header(
    plan: Option<&QueryPlan>,
    metrics: &[PlanMetric],
    variant_label: &str,
    raw_text: &str,
    toasts: &adw::ToastOverlay,
) -> (adw::ToggleGroup, gtk4::DropDown, gtk4::Box) {
    let header = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(8)
        .margin_top(6)
        .margin_bottom(6)
        .margin_start(6)
        .margin_end(6)
        .build();

    let toggle = adw::ToggleGroup::new();
    let tree_toggle = adw::Toggle::builder().name("tree").label(gettext("Tree")).build();
    tree_toggle.set_enabled(plan.is_some());
    toggle.add(tree_toggle);
    toggle.add(adw::Toggle::builder().name("raw").label(gettext("Raw")).build());
    toggle.update_property(&[gtk4::accessible::Property::Label(&gettext("Plan view"))]);
    header.append(&toggle);

    let metric_labels: Vec<String> = metrics.iter().map(|metric| metric_label(*metric)).collect();
    let refs: Vec<&str> = metric_labels.iter().map(String::as_str).collect();
    let metric_dropdown = gtk4::DropDown::from_strings(&refs);
    metric_dropdown.set_visible(plan.is_some() && metrics.len() > 1);
    metric_dropdown.update_property(&[gtk4::accessible::Property::Label(&gettext("Plan metric"))]);
    header.append(&metric_dropdown);

    let summary = gtk4::Label::builder()
        .label(timing_summary(plan, variant_label))
        .hexpand(true)
        .halign(gtk4::Align::End)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .build();
    summary.add_css_class("dim-label");
    summary.add_css_class("caption");
    header.append(&summary);

    let copy_button = gtk4::Button::from_icon_name(icons::EDIT_COPY);
    copy_button.add_css_class("flat");
    crate::ui::a11y::describe_icon_button(&copy_button, &gettext("Copy Raw Plan"), None);
    let copied = raw_text.to_owned();
    let overlay = toasts.downgrade();
    copy_button.connect_clicked(move |button| {
        let overlay = overlay.clone();
        copy_text(button, copied.clone(), move |message| {
            if let Some(overlay) = overlay.upgrade() {
                overlay.add_toast(crate::ui::plain_toast(message));
            }
        });
    });
    header.append(&copy_button);

    (toggle, metric_dropdown, header)
}

fn wire_view_toggle(
    toggle: &adw::ToggleGroup,
    stack: &gtk4::Stack,
    metric_dropdown: &gtk4::DropDown,
    has_tree: bool,
    multiple_metrics: bool,
) {
    let initial = if has_tree { "tree" } else { "raw" };
    toggle.set_active_name(Some(initial));
    stack.set_visible_child_name(initial);
    metric_dropdown.set_visible(has_tree && multiple_metrics);

    let stack = stack.downgrade();
    let metric_dropdown = metric_dropdown.downgrade();
    toggle.connect_active_name_notify(move |group| {
        let Some(name) = group.active_name() else {
            return;
        };
        if let Some(stack) = stack.upgrade() {
            stack.set_visible_child_name(&name);
        }
        if let Some(dropdown) = metric_dropdown.upgrade() {
            dropdown.set_visible(has_tree && multiple_metrics && name.as_str() == "tree");
        }
    });
}

fn build_tree_state(plan: &QueryPlan, initial_metric: PlanMetric) -> Rc<TreeState> {
    let store = gio::ListStore::new::<PlanRowItem>();
    let selection = gtk4::SingleSelection::new(Some(store.clone()));
    selection.set_autoselect(false);
    selection.set_can_unselect(true);
    let state = Rc::new(TreeState {
        plan: plan.clone(),
        store,
        selection,
        collapsed: RefCell::new(BTreeSet::new()),
        metric: Cell::new(initial_metric),
    });
    state.rebuild();
    state
}

fn wire_metric_dropdown(dropdown: &gtk4::DropDown, metrics: &[PlanMetric], state: &Rc<TreeState>) {
    if metrics.len() <= 1 {
        return;
    }
    let choices = metrics.to_vec();
    let state = Rc::downgrade(state);
    dropdown.connect_selected_notify(move |dropdown| {
        let Some(state) = state.upgrade() else {
            return;
        };
        let index = usize::try_from(dropdown.selected()).unwrap_or(0);
        if let Some(metric) = choices.get(index).copied() {
            state.metric.set(metric);
            state.rebuild();
        }
    });
}

fn build_tree_page(state: &Rc<TreeState>, show_bars: bool) -> gtk4::ScrolledWindow {
    let factory = gtk4::SignalListItemFactory::new();
    // The factory owns `state` so it lives for as long as the list view.
    // `TreeState` holds no reference back to the list view or factory.
    let state_for_setup = Rc::clone(state);
    factory.connect_setup(move |_, object| {
        let Some(list_item) = object.downcast_ref::<gtk4::ListItem>() else {
            return;
        };
        let widgets = RowWidgets::new(list_item, &Rc::downgrade(&state_for_setup));
        list_item.set_child(Some(&widgets.root));
    });
    factory.connect_bind(move |_, object| {
        let Some(list_item) = object.downcast_ref::<gtk4::ListItem>() else {
            return;
        };
        let Some(item) = list_item.item().and_downcast::<PlanRowItem>() else {
            return;
        };
        let (Some(row), Some(root)) = (item.row(), list_item.child()) else {
            return;
        };
        bind_row(&root, &row, show_bars);
    });

    let list_view = gtk4::ListView::new(Some(state.selection.clone()), Some(factory));
    list_view.add_css_class("tp-plan-list");
    list_view.update_property(&[gtk4::accessible::Property::Label(&gettext("Query plan tree"))]);

    let state_for_activate = Rc::downgrade(state);
    list_view.connect_activate(move |_, position| {
        let Some(state) = state_for_activate.upgrade() else {
            return;
        };
        let Some(item) = state.store.item(position).and_downcast::<PlanRowItem>() else {
            return;
        };
        if let Some(row) = item.row()
            && row.has_children
        {
            state.toggle_path(row.path);
        }
    });

    gtk4::ScrolledWindow::builder()
        .hexpand(true)
        .vexpand(true)
        .child(&list_view)
        .build()
}

struct RowWidgets {
    root: gtk4::Box,
}

impl RowWidgets {
    fn new(list_item: &gtk4::ListItem, state: &std::rc::Weak<TreeState>) -> Self {
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(8)
            .margin_top(4)
            .margin_bottom(4)
            .margin_start(8)
            .margin_end(8)
            .build();
        root.add_css_class("tp-plan-row");

        let toggle = gtk4::Button::builder().valign(gtk4::Align::Center).build();
        toggle.add_css_class("flat");
        toggle.add_css_class("tp-plan-disclosure");
        let item_weak = list_item.downgrade();
        let state_weak = state.clone();
        toggle.connect_clicked(move |_| {
            let (Some(list_item), Some(state)) = (item_weak.upgrade(), state_weak.upgrade()) else {
                return;
            };
            if let Some(row) = list_item
                .item()
                .and_downcast::<PlanRowItem>()
                .and_then(|item| item.row())
                && row.has_children
            {
                state.toggle_path(row.path);
            }
        });
        root.append(&toggle);

        let spacer = gtk4::Box::builder().width_request(24).visible(false).build();
        root.append(&spacer);

        let text_box = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(2)
            .hexpand(true)
            .valign(gtk4::Align::Center)
            .build();
        let top_line = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .build();
        let title = gtk4::Label::builder()
            .xalign(0.0)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build();
        let badge = gtk4::Label::builder()
            .label(gettext("Costliest"))
            .visible(false)
            .build();
        badge.add_css_class("tp-plan-badge");
        badge.add_css_class("caption");
        top_line.append(&title);
        top_line.append(&badge);
        let subtitle = gtk4::Label::builder()
            .xalign(0.0)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build();
        subtitle.add_css_class("dim-label");
        subtitle.add_css_class("caption");
        text_box.append(&top_line);
        text_box.append(&subtitle);
        root.append(&text_box);

        let bar = gtk4::ProgressBar::builder()
            .width_request(72)
            .valign(gtk4::Align::Center)
            .build();
        bar.add_css_class("tp-plan-bar");
        root.append(&bar);

        let metric = gtk4::Label::builder().width_chars(6).xalign(1.0).build();
        metric.add_css_class("monospace");
        metric.add_css_class("caption");
        root.append(&metric);

        let details = gtk4::MenuButton::builder()
            .icon_name(icons::VIEW_MORE)
            .valign(gtk4::Align::Center)
            .tooltip_text(gettext("Node Details"))
            .visible(false)
            .build();
        details.add_css_class("flat");
        details.update_property(&[gtk4::accessible::Property::Label(&gettext("Node Details"))]);
        root.append(&details);

        Self { root }
    }
}

fn bind_row(root: &gtk4::Widget, row: &PlanRow, show_bars: bool) {
    let indent = i32::try_from(row.depth.min(20) * 18).unwrap_or(0);
    if row.is_costliest {
        root.add_css_class("tp-plan-costliest");
    } else {
        root.remove_css_class("tp-plan-costliest");
    }

    let Some(toggle) = root.first_child().and_downcast::<gtk4::Button>() else {
        return;
    };
    let Some(spacer) = toggle.next_sibling() else {
        return;
    };
    let Some(text_box) = spacer.next_sibling() else {
        return;
    };
    let Some(bar) = text_box.next_sibling().and_downcast::<gtk4::ProgressBar>() else {
        return;
    };
    let Some(metric) = bar.next_sibling().and_downcast::<gtk4::Label>() else {
        return;
    };
    let Some(details) = metric.next_sibling().and_downcast::<gtk4::MenuButton>() else {
        return;
    };

    toggle.set_margin_start(indent);
    spacer.set_margin_start(indent);
    toggle.set_visible(row.has_children);
    spacer.set_visible(!row.has_children);
    if row.has_children {
        let (icon, action) = if row.is_collapsed {
            (icons::GO_NEXT, gettext("Expand node"))
        } else {
            (icons::PAN_DOWN, gettext("Collapse node"))
        };
        toggle.set_icon_name(icon);
        toggle.set_tooltip_text(Some(&action));
        toggle.update_property(&[gtk4::accessible::Property::Label(&format!("{action}: {}", row.label))]);
    }

    if let Some(top_line) = text_box.first_child() {
        if let Some(title) = top_line.first_child().and_downcast::<gtk4::Label>() {
            title.set_label(&row.label);
            if row.is_costliest {
                title.add_css_class("heading");
            } else {
                title.remove_css_class("heading");
            }
        }
        if let Some(badge) = top_line.last_child().and_downcast::<gtk4::Label>() {
            badge.set_visible(row.is_costliest);
        }
    }
    if let Some(subtitle) = text_box.last_child().and_downcast::<gtk4::Label>() {
        let text = node_subtitle(row);
        subtitle.set_visible(!text.is_empty());
        subtitle.set_label(&text);
    }

    bar.set_visible(show_bars);
    metric.set_visible(show_bars);
    bar.set_fraction(row.magnitude.clamp(0.0, 1.0));
    if row.is_costliest {
        bar.add_css_class("tp-plan-bar-costliest");
    } else {
        bar.remove_css_class("tp-plan-bar-costliest");
    }
    let bar_label = if row.metric_text.is_empty() {
        row.label.clone()
    } else {
        format!("{}: {}", row.label, row.metric_text)
    };
    bar.update_property(&[gtk4::accessible::Property::Label(&bar_label)]);
    metric.set_label(&row.metric_text);

    details.set_visible(!row.detail_lines.is_empty());
    if row.detail_lines.is_empty() {
        details.set_popover(None::<&gtk4::Popover>);
        root.set_tooltip_text(None);
    } else {
        details.set_popover(Some(&detail_popover(&row.detail_lines)));
        let summary = row
            .detail_lines
            .iter()
            .take(4)
            .map(|(key, value)| format!("{key}: {value}"))
            .collect::<Vec<_>>()
            .join("\n");
        root.set_tooltip_text(Some(&summary));
    }
}

fn detail_popover(lines: &[(String, String)]) -> gtk4::Popover {
    let grid = gtk4::Grid::builder()
        .row_spacing(4)
        .column_spacing(12)
        .margin_top(8)
        .margin_bottom(8)
        .margin_start(8)
        .margin_end(8)
        .build();
    for (row_index, (key, value)) in lines.iter().enumerate() {
        let row = i32::try_from(row_index).unwrap_or(i32::MAX);
        let key_label = gtk4::Label::builder()
            .label(key)
            .xalign(0.0)
            .valign(gtk4::Align::Start)
            .build();
        key_label.add_css_class("dim-label");
        key_label.add_css_class("caption");
        let value_label = gtk4::Label::builder()
            .label(value)
            .xalign(0.0)
            .selectable(true)
            .wrap(true)
            .max_width_chars(48)
            .build();
        value_label.add_css_class("monospace");
        value_label.add_css_class("caption");
        grid.attach(&key_label, 0, row, 1, 1);
        grid.attach(&value_label, 1, row, 1, 1);
    }
    let scrolled = gtk4::ScrolledWindow::builder()
        .max_content_height(260)
        .propagate_natural_height(true)
        .propagate_natural_width(true)
        .child(&grid)
        .build();
    gtk4::Popover::builder().child(&scrolled).build()
}

fn build_raw_page(raw_text: &str, settings: Option<&Rc<AppSettings>>) -> gtk4::ScrolledWindow {
    let buffer = sourceview5::Buffer::new(None);
    buffer.set_language(sourceview5::LanguageManager::default().language("json").as_ref());
    buffer.set_text(raw_text);
    let guards = RefCell::new(crate::ui::source_dialog::follow_scheme(&buffer, settings));
    let view = sourceview5::View::with_buffer(&buffer);
    view.set_editable(false);
    view.set_cursor_visible(true);
    view.set_monospace(true);
    view.set_show_line_numbers(true);
    view.set_top_margin(8);
    view.set_bottom_margin(8);
    view.set_left_margin(8);
    view.set_right_margin(8);
    view.update_property(&[gtk4::accessible::Property::Label(&gettext("Raw query plan"))]);
    view.connect_destroy(move |view| {
        guards.borrow_mut().clear();
        crate::ui::text_view_teardown::release(view);
    });
    gtk4::ScrolledWindow::builder()
        .hexpand(true)
        .vexpand(true)
        .child(&view)
        .build()
}

fn node_subtitle(row: &PlanRow) -> String {
    let mut parts = Vec::new();
    if let Some(rows) = row.node.estimated_rows {
        parts.push(gettext_f("Rows: {n}", &[("n", &rows.to_string())]));
    }
    if let Some(total) = row.node.estimated_total_cost.filter(|cost| cost.is_finite()) {
        let range = match row.node.estimated_startup_cost.filter(|cost| cost.is_finite()) {
            Some(startup) => format!("{startup:.2}..{total:.2}"),
            None => format!("{total:.2}"),
        };
        parts.push(gettext_f("Cost: {range}", &[("range", &range)]));
    }
    parts.join(" · ")
}

fn metric_label(metric: PlanMetric) -> String {
    match metric {
        PlanMetric::Cost => gettext("Cost"),
        PlanMetric::Rows => gettext("Rows"),
    }
}

fn timing_summary(plan: Option<&QueryPlan>, variant_label: &str) -> String {
    let Some(plan) = plan else {
        return variant_label.to_owned();
    };
    let mut parts = Vec::new();
    if let Some(planning) = plan.planning_time {
        parts.push(gettext_f("Planning {ms} ms", &[("ms", &format!("{planning:.2}"))]));
    }
    if let Some(execution) = plan.execution_time {
        parts.push(gettext_f("Execution {ms} ms", &[("ms", &format!("{execution:.2}"))]));
    }
    if parts.is_empty() {
        variant_label.to_owned()
    } else {
        parts.join(" · ")
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::plan::{ExplainPlanFormat, parse};

    use super::*;

    const SAMPLE_JSON: &str = r#"[
      {
        "Plan": {
          "Node Type": "Limit",
          "Startup Cost": 0.0,
          "Total Cost": 0.04,
          "Plan Rows": 2,
          "Plan Width": 4,
          "Plans": [
            {
              "Node Type": "Seq Scan",
              "Relation Name": "orders",
              "Schema": "public",
              "Startup Cost": 0.0,
              "Total Cost": 5.0,
              "Plan Rows": 100,
              "Plan Width": 4
            }
          ]
        },
        "Planning Time": 0.12
      }
    ]"#;

    #[gtk4::test]
    fn parsed_plan_shows_tree_metrics_and_switches_to_raw() {
        crate::register_test_resources();
        let plan = parse(ExplainPlanFormat::POSTGRES_JSON.as_str(), SAMPLE_JSON).expect("parses");
        let page = build_plan_page(Some(&plan), SAMPLE_JSON, "EXPLAIN", false, None);
        let stack = crate::test_support::first_descendant_of_type::<gtk4::Stack>(&page.widget).expect("stack");
        let toggle = crate::test_support::first_descendant_of_type::<adw::ToggleGroup>(&page.widget).expect("toggle");
        let dropdown =
            crate::test_support::first_descendant_of_type::<gtk4::DropDown>(&page.widget).expect("metric dropdown");

        assert_eq!(stack.visible_child_name().as_deref(), Some("tree"));
        assert!(dropdown.is_visible());

        toggle.set_active_name(Some("raw"));
        assert_eq!(stack.visible_child_name().as_deref(), Some("raw"));
        assert!(!dropdown.is_visible());
        assert_eq!(
            crate::test_support::unlabelled_icon_buttons(&page.widget),
            Vec::<String>::new()
        );
        assert_eq!(
            crate::test_support::tooltips_with_keys(&page.widget),
            Vec::<String>::new()
        );
    }

    #[gtk4::test]
    fn unparsed_plan_defaults_to_raw_with_banner() {
        crate::register_test_resources();
        let page = build_plan_page(None, "Seq Scan on orders", "EXPLAIN", false, None);
        let stack = crate::test_support::first_descendant_of_type::<gtk4::Stack>(&page.widget).expect("stack");
        let dropdown =
            crate::test_support::first_descendant_of_type::<gtk4::DropDown>(&page.widget).expect("metric dropdown");
        let banner = crate::test_support::first_descendant_of_type::<adw::Banner>(&page.widget).expect("banner");

        assert_eq!(stack.visible_child_name().as_deref(), Some("raw"));
        assert!(!dropdown.is_visible());
        assert!(banner.is_revealed());
        assert!(banner.title().contains("Could not parse"));

        let truncated_page = build_plan_page(None, "[{\"Plan\":", "EXPLAIN", true, None);
        let truncated_banner =
            crate::test_support::first_descendant_of_type::<adw::Banner>(&truncated_page.widget).expect("banner");
        assert!(truncated_banner.is_revealed());
        assert!(truncated_banner.title().contains("size limit"));
    }

    #[gtk4::test]
    fn single_metric_plan_hides_metric_dropdown() {
        crate::register_test_resources();
        let raw = r#"[{"Plan": {"Node Type": "Seq Scan", "Plan Rows": 10}}]"#;
        let plan = parse(ExplainPlanFormat::POSTGRES_JSON.as_str(), raw).expect("parses");
        let page = build_plan_page(Some(&plan), raw, "EXPLAIN", false, None);
        let dropdown =
            crate::test_support::first_descendant_of_type::<gtk4::DropDown>(&page.widget).expect("metric dropdown");

        assert!(!dropdown.is_visible());
    }

    #[gtk4::test]
    fn bare_plan_hides_progress_bar_and_ignores_non_finite_costs() {
        let mut plan = parse(
            ExplainPlanFormat::POSTGRES_JSON.as_str(),
            r#"[{"Plan": {"Node Type": "Result"}}]"#,
        )
        .expect("parses bare plan");
        plan.root.estimated_startup_cost = Some(f64::NAN);
        plan.root.estimated_total_cost = Some(f64::INFINITY);
        let rows = flatten_plan(&plan, PlanMetric::Cost, &BTreeSet::new());
        assert!(node_subtitle(&rows[0]).is_empty());

        let page = build_plan_page(Some(&plan), "{}", "EXPLAIN", false, None);
        let window = crate::test_support::OwnedWindow::presented(gtk4::Window::builder().child(&page.widget).build());
        crate::test_support::drain_main_context();
        if let Some(bar) = crate::test_support::first_descendant_of_type::<gtk4::ProgressBar>(&*window) {
            assert!(!bar.get_visible());
        }
    }

    #[gtk4::test]
    fn tree_state_collapses_and_expands_branches() {
        let plan = parse(ExplainPlanFormat::POSTGRES_JSON.as_str(), SAMPLE_JSON).expect("parses");
        let state = build_tree_state(&plan, PlanMetric::Cost);
        assert_eq!(state.store.n_items(), 2);

        state.toggle_path(vec![]);
        assert_eq!(state.store.n_items(), 1);

        state.toggle_path(vec![]);
        assert_eq!(state.store.n_items(), 2);
    }
}

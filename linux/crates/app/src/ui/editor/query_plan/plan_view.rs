use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gio, glib};
use libadwaita as adw;
use libadwaita::prelude::*;
use tablepro_core::plan::{PlanMetric, PlanScale, QueryPlan, QueryPlanNode};
use tablepro_linux_platform::AppSettings;

use super::plan_row::{PlanRow, metric_name, row_count, step_title};
use crate::i18n::{gettext, gettext_f};
use crate::ui::editor::run_log::PlanAnswer;

const TREE: &str = "tree";

mod imp {
    use libadwaita::subclass::prelude::*;

    use super::*;

    #[derive(Default, gtk::CompositeTemplate)]
    #[template(resource = "/app/tablepro/TablePro/ui/query-plan-view.ui")]
    pub struct QueryPlanView {
        #[template_child]
        pub toasts: TemplateChild<adw::ToastOverlay>,
        #[template_child]
        pub switcher: TemplateChild<adw::InlineViewSwitcher>,
        #[template_child]
        pub metric_picker: TemplateChild<gtk::DropDown>,
        #[template_child]
        pub summary: TemplateChild<gtk::Label>,
        #[template_child]
        pub copy_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub details_toggle: TemplateChild<gtk::ToggleButton>,
        #[template_child]
        pub banner: TemplateChild<adw::Banner>,
        #[template_child]
        pub stack: TemplateChild<adw::ViewStack>,
        #[template_child]
        pub split_view: TemplateChild<adw::OverlaySplitView>,
        #[template_child]
        pub tree: TemplateChild<gtk::ListView>,
        #[template_child]
        pub details: TemplateChild<gtk::ScrolledWindow>,
        #[template_child]
        pub raw_page: TemplateChild<adw::Bin>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for QueryPlanView {
        const NAME: &'static str = "TableProQueryPlanView";
        type Type = super::QueryPlanView;
        type ParentType = adw::Bin;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(object: &glib::subclass::InitializingObject<Self>) {
            object.init_template();
        }
    }

    impl ObjectImpl for QueryPlanView {}
    impl WidgetImpl for QueryPlanView {}
    impl BinImpl for QueryPlanView {}
}

glib::wrapper! {
    /// A statement's plan as a tree with the selected step's details beside it,
    /// and as the text the server sent. Only the text when that is no plan the
    /// app can read.
    pub struct QueryPlanView(ObjectSubclass<imp::QueryPlanView>)
        @extends adw::Bin, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl QueryPlanView {
    pub(crate) fn new(answer: &PlanAnswer, settings: Option<&Rc<AppSettings>>) -> Self {
        let view: Self = glib::Object::new();
        let imp = view.imp();
        imp.summary.set_label(&plan_summary(answer));
        view.offer_copy(answer.raw_text.clone());
        view.show_raw(&answer.raw_text, settings);
        imp.banner.set_revealed(answer.plan.is_none());
        match &answer.plan {
            Some(plan) => view.show_tree(plan),
            None => {
                imp.stack.set_visible_child(&*imp.raw_page);
                for only_with_tree in [
                    imp.switcher.upcast_ref::<gtk::Widget>(),
                    imp.metric_picker.upcast_ref(),
                    imp.details_toggle.upcast_ref(),
                ] {
                    only_with_tree.set_visible(false);
                }
            }
        }
        view
    }

    fn offer_copy(&self, raw_text: String) {
        let toasts = self.imp().toasts.downgrade();
        self.imp().copy_button.connect_clicked(move |button| {
            crate::ui::clipboard::copy_text(button, raw_text.clone(), |message| {
                if let Some(toasts) = toasts.upgrade() {
                    toasts.add_toast(crate::ui::plain_toast(message));
                }
            });
        });
    }

    fn show_raw(&self, raw_text: &str, settings: Option<&Rc<AppSettings>>) {
        // Every format the app reads so far is JSON or plain text, which has no language to color.
        let language = if raw_text.trim_start().starts_with(['[', '{']) {
            "json"
        } else {
            ""
        };
        let (text, release) =
            crate::ui::source_dialog::source_text(raw_text, language, &gettext("Raw Query Plan"), settings);
        text.connect_destroy(move |_| release());
        self.imp().raw_page.set_child(Some(&text));
    }

    fn show_tree(&self, plan: &QueryPlan) {
        let imp = self.imp();
        let scale = PlanScale::of(plan);
        let metrics = scale.metrics();
        let names: Vec<String> = metrics.iter().map(|metric| metric_name(*metric)).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        crate::ui::combo_value::shorten_value(&imp.metric_picker);
        imp.metric_picker.set_model(Some(&gtk::StringList::new(&names)));

        // The bars and the details belong to the tree, so their controls leave with it.
        let several_metrics = metrics.len() > 1;
        imp.metric_picker.set_visible(several_metrics);
        let (picker, toggle) = (imp.metric_picker.downgrade(), imp.details_toggle.downgrade());
        imp.stack.connect_visible_child_name_notify(move |stack| {
            let tree = stack.visible_child_name().as_deref() == Some(TREE);
            if let (Some(picker), Some(toggle)) = (picker.upgrade(), toggle.upgrade()) {
                picker.set_visible(tree && several_metrics);
                toggle.set_visible(tree);
            }
        });

        let roots = gio::ListStore::new::<glib::BoxedAnyObject>();
        roots.append(&Step::tree(plan.root.clone(), &mut Vec::new(), &scale));
        let chart = Rc::new(Chart {
            scale,
            metrics,
            picker: imp.metric_picker.get(),
        });
        let model = gtk::TreeListModel::new(roots, false, true, |item| {
            let step = item.downcast_ref::<glib::BoxedAnyObject>()?.borrow::<Step>();
            step.children.clone().map(Cast::upcast)
        });
        let selection = gtk::SingleSelection::new(Some(model));
        let details = imp.details.downgrade();
        let show_details = move |selection: &gtk::SingleSelection| {
            let step = selection
                .selected_item()
                .and_downcast::<gtk::TreeListRow>()
                .and_then(|row| Step::of(&row));
            if let (Some(details), Some(step)) = (details.upgrade(), step) {
                details.set_child(Some(&step_details(&step.borrow::<Step>().node)));
            }
        };
        show_details(&selection);
        selection.connect_selected_item_notify(show_details);
        imp.tree.set_factory(Some(&step_factory(chart)));
        imp.tree.set_model(Some(&selection));
        imp.tree.connect_activate(|tree, position| {
            let row = tree
                .model()
                .and_then(|model| model.item(position))
                .and_downcast::<gtk::TreeListRow>();
            if let Some(row) = row {
                row.set_expanded(!row.is_expanded());
            }
        });
    }
}

/// What the bars show: a plan's figures, and the metric picked for them.
pub(super) struct Chart {
    pub(super) scale: PlanScale,
    metrics: Vec<PlanMetric>,
    pub(super) picker: gtk::DropDown,
}

impl Chart {
    pub(super) fn metric(&self) -> Option<PlanMetric> {
        self.metrics.get(usize::try_from(self.picker.selected()).ok()?).copied()
    }
}

/// A step of the plan as the tree's model holds it: the node without its
/// children, and those as steps.
pub(super) struct Step {
    pub(super) node: QueryPlanNode,
    pub(super) costliest: bool,
    children: Option<gio::ListStore>,
}

impl Step {
    // As deep as the plan, which the parser keeps under 512 levels.
    fn tree(mut node: QueryPlanNode, path: &mut Vec<usize>, scale: &PlanScale) -> glib::BoxedAnyObject {
        let below = std::mem::take(&mut node.children);
        let children = (!below.is_empty()).then(gio::ListStore::new::<glib::BoxedAnyObject>);
        if let Some(children) = &children {
            for (index, child) in below.into_iter().enumerate() {
                path.push(index);
                children.append(&Self::tree(child, path, scale));
                path.pop();
            }
        }
        glib::BoxedAnyObject::new(Self {
            node,
            costliest: scale.is_costliest(path),
            children,
        })
    }

    pub(super) fn of(row: &gtk::TreeListRow) -> Option<glib::BoxedAnyObject> {
        row.item().and_downcast()
    }
}

// The list item is not focusable, so the keyboard focus is on the expander, whose keys open and fold the step.
fn step_factory(chart: Rc<Chart>) -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    let binding = chart.clone();
    factory.connect_setup(move |_, object| {
        let Some(item) = object.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        item.set_focusable(false);
        let expander = gtk::TreeExpander::new();
        expander.set_indent_for_icon(true);
        expander.set_child(Some(&PlanRow::new(item, &chart)));
        crate::ui::a11y::follow_expansion(&expander);
        item.set_child(Some(&expander));
    });
    factory.connect_bind(move |_, object| {
        let Some((item, expander)) = shown_in(object) else {
            return;
        };
        expander.set_list_row(item.item().and_downcast_ref::<gtk::TreeListRow>());
        if let Some(row) = expander.child().and_downcast::<PlanRow>() {
            row.show(&binding);
        }
    });
    factory.connect_unbind(|_, object| {
        if let Some((_, expander)) = shown_in(object) {
            expander.set_list_row(None);
        }
    });
    factory
}

fn shown_in(object: &glib::Object) -> Option<(&gtk::ListItem, gtk::TreeExpander)> {
    let item = object.downcast_ref::<gtk::ListItem>()?;
    Some((item, item.child().and_downcast()?))
}

fn step_details(node: &QueryPlanNode) -> gtk::Widget {
    let group = adw::PreferencesGroup::builder()
        .title(glib::markup_escape_text(&step_title(node)))
        .margin_top(12)
        .margin_bottom(12)
        .margin_start(12)
        .margin_end(12)
        .build();
    for (name, value) in step_facts(node) {
        let row = adw::ActionRow::builder()
            .use_markup(false)
            .title(name)
            .subtitle(value)
            .subtitle_selectable(true)
            .css_classes(["property"])
            .build();
        group.add(&row);
    }
    group.upcast()
}

// The engine's own properties keep the names it gives them, which its manual explains.
fn step_facts(node: &QueryPlanNode) -> Vec<(String, String)> {
    let reported = [
        (gettext("Table"), node.relation.clone()),
        (gettext("Schema"), node.schema.clone()),
        (gettext("Cost"), node.cost_range_text(2)),
        (gettext("Rows"), row_count(node)),
        (gettext("Width"), node.estimated_width.map(|width| width.to_string())),
    ];
    let own = node
        .visible_properties()
        .map(|(name, value)| (name.to_owned(), value.to_owned()));
    reported
        .into_iter()
        .filter_map(|(name, value)| Some((name, value.filter(|value| !value.is_empty())?)))
        .chain(own)
        .collect()
}

// The whole plan's figures, or how the plan was asked for when it reports none.
fn plan_summary(answer: &PlanAnswer) -> String {
    let millis = |value: f64| format!("{value:.2}");
    let figures = answer.plan.as_deref().map(|plan| {
        [
            plan.root
                .estimated_total_cost
                .map(|cost| gettext_f("Total Cost {cost}", &[("cost", &format!("{cost:.2}"))])),
            plan.planning_time
                .map(|time| gettext_f("Planning: {ms} ms", &[("ms", &millis(time))])),
            plan.execution_time
                .map(|time| gettext_f("Execution: {ms} ms", &[("ms", &millis(time))])),
        ]
    });
    let figures: Vec<String> = figures.into_iter().flatten().flatten().collect();
    if figures.is_empty() {
        answer.label.to_owned()
    } else {
        figures.join(" · ")
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tablepro_core::plan::{ExplainPlanFormat, parse};

    use super::*;
    use crate::test_support::{
        OwnedWindow, after_next_frame, drain_main_context, first_descendant_of_type, wait_until,
    };

    const SORTED_JOIN: &str = r#"[{"Plan": {
        "Node Type": "Sort", "Total Cost": 100.0, "Plan Rows": 20, "Sort Key": ["o.id"],
        "Parallel Aware": false,
        "Plans": [
            {"Node Type": "Seq Scan", "Relation Name": "orders", "Alias": "o", "Schema": "public",
             "Startup Cost": 0.0, "Total Cost": 80.0, "Plan Rows": 12500, "Plan Width": 8,
             "Parallel Aware": false, "Filter": "(total > 10)"},
            {"Node Type": "Hash", "Total Cost": 10.0, "Plan Rows": 5,
             "Plans": [{"Node Type": "Index Scan", "Relation Name": "users", "Total Cost": 10.0, "Plan Rows": 5}]}
        ]}}]"#;

    struct Shown {
        view: QueryPlanView,
        window: OwnedWindow<gtk::Window>,
    }

    fn shown(raw_text: &str) -> Shown {
        shown_at(raw_text, 900)
    }

    fn shown_at(raw_text: &str, width: i32) -> Shown {
        crate::register_test_resources();
        let view = QueryPlanView::new(
            &PlanAnswer {
                plan: parse(ExplainPlanFormat::POSTGRES_JSON.as_str(), raw_text).map(Into::into),
                raw_text: raw_text.to_owned(),
                label: "EXPLAIN",
            },
            None,
        );
        let window = OwnedWindow::presented(
            gtk::Window::builder()
                .child(&view)
                .default_width(width)
                .default_height(500)
                .build(),
        );
        drain_main_context();
        Shown { view, window }
    }

    impl Shown {
        fn selection(&self) -> gtk::SingleSelection {
            self.view
                .imp()
                .tree
                .model()
                .and_downcast()
                .expect("the tree's selection")
        }

        fn row(&self, position: u32) -> gtk::TreeListRow {
            self.selection().item(position).and_downcast().expect("a step")
        }

        fn title_at(&self, position: u32) -> String {
            let step = Step::of(&self.row(position)).expect("a step");
            let step = step.borrow::<Step>();
            step_title(&step.node)
        }

        fn figures(&self) -> Vec<String> {
            let mut figures = Vec::new();
            let mut waiting = vec![self.view.clone().upcast::<gtk::Widget>()];
            while let Some(widget) = waiting.pop() {
                if let Some(row) = widget.downcast_ref::<PlanRow>() {
                    figures.push(row.figure());
                }
                let mut child = widget.last_child();
                while let Some(widget) = child {
                    child = widget.prev_sibling();
                    waiting.push(widget);
                }
            }
            figures
        }
    }

    #[gtk4::test]
    fn a_plan_opens_as_a_tree_with_the_first_step_described() {
        let shown = shown(SORTED_JOIN);
        let imp = shown.view.imp();

        assert_eq!(imp.stack.visible_child_name().as_deref(), Some(TREE));
        assert!(!imp.banner.is_revealed());
        let titles: Vec<String> = (0..shown.selection().n_items())
            .map(|position| shown.title_at(position))
            .collect();
        assert_eq!(
            titles,
            ["Sort", "Seq Scan on orders (o)", "Hash", "Index Scan on users"]
        );
        assert_eq!(imp.summary.label(), "Total Cost 100.00");
        let details =
            first_descendant_of_type::<adw::PreferencesGroup>(&*imp.details).expect("the first step's details");
        assert_eq!(details.title(), "Sort");
    }

    #[gtk4::test]
    fn folding_a_step_keeps_it_selected_and_opens_it_again() {
        let shown = shown(SORTED_JOIN);
        let selection = shown.selection();
        selection.set_selected(2);

        shown.view.imp().tree.emit_by_name::<()>("activate", &[&2u32]);
        assert_eq!(selection.n_items(), 3);
        assert_eq!(selection.selected(), 2);
        assert!(!shown.row(2).is_expanded());

        shown.view.imp().tree.emit_by_name::<()>("activate", &[&2u32]);
        assert_eq!(selection.n_items(), 4);
        assert_eq!(selection.selected(), 2);
    }

    #[gtk4::test]
    fn the_bars_change_metric_without_new_rows() {
        let shown = shown(SORTED_JOIN);
        let selection = shown.selection();
        let changed = Rc::new(std::cell::Cell::new(false));
        let seen = changed.clone();
        selection.connect_items_changed(move |_, _, _, _| seen.set(true));
        assert_eq!(shown.figures(), ["10%", "80%", "0%", "10%"]);

        shown.view.imp().metric_picker.set_selected(1);

        assert_eq!(shown.figures(), ["20", "12,500", "5", "5"]);
        assert!(!changed.get(), "the rows were made again");
    }

    #[gtk4::test]
    fn the_bar_fits_the_narrowest_window_with_the_longest_metric() {
        let shown = shown_at(SORTED_JOIN, 360);
        let imp = shown.view.imp();
        imp.metric_picker.set_selected(1);
        wait_until(Duration::from_secs(10), || {
            imp.split_view.is_collapsed() && !imp.summary.is_visible()
        })
        .expect("the narrow layout");

        // The breakpoint bin asks for its own size only, so what is in it is measured.
        let content = first_descendant_of_type::<adw::ToolbarView>(&shown.view).expect("the bar and the plan");
        let (needs, ..) = content.measure(gtk::Orientation::Horizontal, -1);
        assert!(needs <= 360, "the view needs {needs}px");
        assert!(imp.details_toggle.is_mapped());
        let toggle = imp
            .details_toggle
            .compute_bounds(&shown.view)
            .expect("where Step Details is");
        assert!(
            toggle.x() + toggle.width() <= 360.0,
            "Step Details ends at {}px",
            toggle.x() + toggle.width()
        );
    }

    #[gtk4::test]
    fn the_details_follow_the_selected_step_and_leave_out_what_does_not_apply() {
        let shown = shown(SORTED_JOIN);

        shown.selection().set_selected(1);

        let details = shown.view.imp().details.child().expect("the step's details");
        assert!(
            first_descendant_of_type::<adw::PreferencesGroup>(&details)
                .is_some_and(|group| group.title() == "Seq Scan on orders (o)")
        );
        let step = Step::of(&shown.row(1)).expect("a step");
        let facts = step_facts(&step.borrow::<Step>().node);
        let facts: Vec<(&str, &str)> = facts
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect();
        assert_eq!(
            facts,
            [
                ("Table", "orders"),
                ("Schema", "public"),
                ("Cost", "0.00..80.00"),
                ("Rows", "12,500"),
                ("Width", "8"),
                ("Filter", "(total > 10)"),
            ]
        );
    }

    #[gtk4::test]
    fn the_raw_text_has_no_metric_and_no_details() {
        let shown = shown(SORTED_JOIN);
        let imp = shown.view.imp();
        assert!(imp.metric_picker.is_visible());

        imp.stack.set_visible_child_name("raw");

        assert!(!imp.metric_picker.is_visible());
        assert!(!imp.details_toggle.is_visible());
        assert_eq!(
            crate::test_support::unlabelled_icon_buttons(&shown.view),
            Vec::<String>::new()
        );
    }

    #[gtk4::test]
    fn an_answer_that_is_no_plan_shows_only_its_text_and_says_so() {
        let shown = shown("Seq Scan on orders");
        let imp = shown.view.imp();

        assert_eq!(imp.stack.visible_child_name().as_deref(), Some("raw"));
        assert!(imp.banner.is_revealed());
        assert!(!imp.switcher.is_visible());
        assert!(!imp.metric_picker.is_visible());
        assert_eq!(imp.summary.label(), "EXPLAIN");
    }

    #[gtk4::test]
    fn a_plan_that_reports_no_figures_has_no_bars() {
        let shown = shown(r#"[{"Plan": {"Node Type": "Result"}}]"#);

        assert!(!shown.view.imp().metric_picker.is_visible());
        assert_eq!(shown.figures(), [""]);
        let bar = first_descendant_of_type::<gtk::LevelBar>(&shown.view).expect("the row's bar");
        assert!(!bar.is_visible());
    }

    #[gtk4::test]
    fn a_closed_plan_lets_go_of_its_text() {
        let Shown { view, window } = shown(SORTED_JOIN);
        view.imp().stack.set_visible_child_name("raw");
        drain_main_context();
        let text = first_descendant_of_type::<sourceview5::View>(&view).expect("the raw text");
        assert!(text.buffer().char_count() > 0);

        window.set_child(None::<&gtk::Widget>);
        drop(view);
        after_next_frame(&*window);

        assert_eq!(text.buffer().char_count(), 0);
    }
}

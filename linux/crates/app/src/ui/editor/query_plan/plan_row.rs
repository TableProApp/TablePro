use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{glib, pango};
use tablepro_core::plan::{PlanMetric, QueryPlanNode};

use super::plan_view::{Chart, Step};
use crate::i18n::{gettext, gettext_f};
use crate::ui::format::format_thousands;
use crate::ui::handler_guard::HandlerGuard;

mod imp {
    use std::cell::RefCell;

    use super::*;

    pub struct PlanRow {
        pub(super) title: gtk::Label,
        pub(super) costliest: gtk::Label,
        pub(super) subtitle: gtk::Label,
        pub(super) figure: gtk::Label,
        pub(super) bar: gtk::LevelBar,
        pub(super) item: glib::WeakRef<gtk::ListItem>,
        pub(super) follows_metric: RefCell<Option<HandlerGuard>>,
    }

    // A widget's accessible role is fixed once it is made. The row's label says what the bar and the figure show.
    impl Default for PlanRow {
        fn default() -> Self {
            let label = || {
                gtk::Label::builder()
                    .xalign(0.0)
                    .ellipsize(pango::EllipsizeMode::End)
                    .build()
            };
            let subtitle = label();
            subtitle.add_css_class("caption");
            subtitle.add_css_class("dimmed");
            let costliest = gtk::Label::builder()
                .label(gettext("Costliest"))
                .css_classes(["caption", "tp-tag-pill", "tp-tag-yellow"])
                .build();
            let bar = gtk::LevelBar::builder()
                .width_request(72)
                .valign(gtk::Align::Center)
                .accessible_role(gtk::AccessibleRole::Presentation)
                .build();
            // These color a bar by how full it is, as a battery's. A full bar here is only the largest step.
            for offset in [
                gtk::LEVEL_BAR_OFFSET_LOW,
                gtk::LEVEL_BAR_OFFSET_HIGH,
                gtk::LEVEL_BAR_OFFSET_FULL,
            ] {
                bar.remove_offset_value(Some(offset));
            }
            Self {
                title: label(),
                costliest,
                subtitle,
                figure: gtk::Label::builder()
                    .xalign(1.0)
                    .css_classes(["caption", "numeric"])
                    .build(),
                bar,
                item: glib::WeakRef::new(),
                follows_metric: RefCell::new(None),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for PlanRow {
        const NAME: &'static str = "TableProPlanRow";
        type Type = super::PlanRow;
        type ParentType = gtk::Box;
    }

    impl ObjectImpl for PlanRow {
        fn constructed(&self) {
            self.parent_constructed();
            let heading = gtk::Box::builder().spacing(6).build();
            heading.append(&self.title);
            heading.append(&self.costliest);
            let text = gtk::Box::builder()
                .orientation(gtk::Orientation::Vertical)
                .valign(gtk::Align::Center)
                .hexpand(true)
                .margin_top(4)
                .margin_bottom(4)
                .build();
            text.append(&heading);
            text.append(&self.subtitle);
            let row = self.obj();
            row.set_spacing(8);
            row.append(&text);
            row.append(&self.figure);
            row.append(&self.bar);
        }
    }

    impl WidgetImpl for PlanRow {}
    impl BoxImpl for PlanRow {}
}

glib::wrapper! {
    /// One step of a plan: what it does, what the engine expects of it, and how
    /// large it is by the metric the plan's bars show.
    pub struct PlanRow(ObjectSubclass<imp::PlanRow>)
        @extends gtk::Box, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Orientable;
}

impl PlanRow {
    pub(super) fn new(item: &gtk::ListItem, chart: &Rc<Chart>) -> Self {
        let row: Self = glib::Object::new();
        row.imp().item.set(Some(item));
        let (weak, following) = (row.downgrade(), Rc::downgrade(chart));
        let watch = chart.picker.connect_selected_notify(move |_| {
            if let (Some(row), Some(chart)) = (weak.upgrade(), following.upgrade()) {
                row.show(&chart);
            }
        });
        row.imp()
            .follows_metric
            .replace(Some(HandlerGuard::new(&chart.picker, watch)));
        row
    }

    /// Show the step the row's item holds now.
    pub(super) fn show(&self, chart: &Chart) {
        let imp = self.imp();
        let Some(item) = imp.item.upgrade() else {
            return;
        };
        let Some(step) = item
            .item()
            .and_downcast::<gtk::TreeListRow>()
            .and_then(|row| Step::of(&row))
        else {
            return;
        };
        let step = step.borrow::<Step>();
        let title = step_title(&step.node);
        let subtitle = step_subtitle(&step.node);
        imp.title.set_label(&title);
        imp.costliest.set_visible(step.costliest);
        imp.subtitle.set_label(&subtitle);
        imp.subtitle.set_visible(!subtitle.is_empty());

        let metric = chart.metric();
        let share = metric.and_then(|metric| chart.scale.share(&step.node, metric));
        imp.bar.set_visible(share.is_some());
        imp.bar.set_value(share.unwrap_or_default());
        let figure = metric.zip(share).map(|(metric, share)| match metric {
            PlanMetric::SelfCost => format!("{:.0}%", share * 100.0),
            PlanMetric::EstimatedRows => row_count(&step.node).unwrap_or_default(),
        });
        imp.figure.set_label(figure.as_deref().unwrap_or_default());

        let costliest = step.costliest.then(|| gettext("Costliest"));
        let measured = metric
            .zip(figure)
            .map(|(metric, figure)| format!("{}: {figure}", metric_name(metric)));
        let spoken: Vec<String> = [Some(title), costliest, measured, Some(subtitle)]
            .into_iter()
            .flatten()
            .filter(|part| !part.is_empty())
            .collect();
        let spoken = spoken.join(", ");
        item.set_accessible_label(&spoken);
        if let Some(expander) = item.child() {
            expander.update_property(&[gtk::accessible::Property::Label(&spoken)]);
        }
    }
}

#[cfg(test)]
impl PlanRow {
    pub(super) fn figure(&self) -> String {
        self.imp().figure.label().into()
    }
}

/// The metric as the Mac app names it.
pub(super) fn metric_name(metric: PlanMetric) -> String {
    match metric {
        PlanMetric::SelfCost => gettext("Self Cost"),
        PlanMetric::EstimatedRows => gettext("Estimated Rows"),
    }
}

pub(super) fn step_title(node: &QueryPlanNode) -> String {
    let named = |name: &Option<String>| name.clone().filter(|name| !name.is_empty());
    let Some(relation) = named(&node.relation) else {
        return node.operation.clone();
    };
    match named(&node.alias).filter(|alias| *alias != relation) {
        Some(alias) => gettext_f(
            "{operation} on {table} ({alias})",
            &[("operation", &node.operation), ("table", &relation), ("alias", &alias)],
        ),
        None => gettext_f(
            "{operation} on {table}",
            &[("operation", &node.operation), ("table", &relation)],
        ),
    }
}

fn step_subtitle(node: &QueryPlanNode) -> String {
    let cost = node
        .cost_range_text(2)
        .map(|cost| gettext_f("Cost: {cost}", &[("cost", &cost)]));
    let rows = row_count(node).map(|rows| gettext_f("Rows: {rows}", &[("rows", &rows)]));
    [cost, rows].into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

pub(super) fn row_count(node: &QueryPlanNode) -> Option<String> {
    let rows = u64::try_from(node.estimated_rows?).ok()?;
    Some(format_thousands(rows))
}

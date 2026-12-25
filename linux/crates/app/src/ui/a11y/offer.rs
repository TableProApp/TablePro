use gtk4 as gtk;
use gtk4::prelude::*;

/// Turn a control off with the reason, in its tooltip and for screen
/// readers, or back on.
pub(crate) fn offer(widget: &impl IsA<gtk::Widget>, refused: Option<&str>) {
    let widget = widget.upcast_ref::<gtk::Widget>();
    widget.set_sensitive(refused.is_none());
    widget.set_tooltip_text(refused);
    match refused {
        Some(reason) => widget.update_property(&[gtk::accessible::Property::Description(reason)]),
        None => widget.reset_property(gtk::AccessibleProperty::Description),
    }
}

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gdk, glib, graphene, gsk, pango};
use tablepro_terminal::{
    CellPoint, Frame, FrameCell, KeyAction, MouseAction, MouseButton, MouseEvent, Notify, ScrollTarget, Scrollbar,
    Session, SessionEvent, SessionView, SurfaceSize, TermSize, TextModel, Theme,
};

use super::a11y::A11yState;
use super::input;
use super::keys::RightSide;
use super::render::{self, CellMetrics, GlyphCache, Painter};
use super::{AppKey, TerminalView as Wrapper};

// Space between the grid and the view's edges, as GNOME's terminals leave it.
pub(super) const PADDING: f64 = 6.0;

const SELECTION: gdk::RGBA = gdk::RGBA::new(0.21, 0.52, 0.89, 0.35);
const SEARCH_MATCH: gdk::RGBA = gdk::RGBA::new(0.96, 0.83, 0.18, 0.45);
const SEARCH_CURRENT: gdk::RGBA = gdk::RGBA::new(1.0, 0.47, 0.0, 0.6);

type EventHandler = Rc<dyn Fn(&Wrapper, &SessionEvent)>;
type MenuHandler = Rc<dyn Fn(&Wrapper, f64, f64)>;
type AppKeyHandler = Rc<dyn Fn(&Wrapper, AppKey)>;

#[derive(Default)]
pub(super) struct Handlers {
    pub(super) event: Vec<EventHandler>,
    pub(super) menu: Vec<MenuHandler>,
    pub(super) app_key: Vec<AppKeyHandler>,
}

pub(super) struct CursorScene {
    pub(super) rects: Vec<graphene::Rect>,
    pub(super) color: gdk::RGBA,
    pub(super) text: Option<gsk::RenderNode>,
}

#[derive(Default)]
pub(super) struct Scene {
    pub(super) background: u32,
    pub(super) foreground: u32,
    pub(super) cols: u16,
    pub(super) lines: Vec<Option<gsk::RenderNode>>,
    pub(super) overlays: Vec<(graphene::Rect, gdk::RGBA)>,
    pub(super) cursor: Option<CursorScene>,
    pub(super) cursor_cell: Option<(u16, u16)>,
}

pub(super) struct Preedit {
    pub(super) text: String,
    pub(super) cursor: usize,
}

#[derive(glib::Properties)]
#[properties(wrapper_type = super::TerminalView)]
pub struct TerminalView {
    #[property(override_interface = gtk::Scrollable, get, set = Self::set_hadjustment)]
    hadjustment: RefCell<Option<gtk::Adjustment>>,
    #[property(override_interface = gtk::Scrollable, get, set = Self::set_vadjustment)]
    vadjustment: RefCell<Option<gtk::Adjustment>>,
    #[property(override_interface = gtk::Scrollable, get, set)]
    hscroll_policy: Cell<gtk::ScrollablePolicy>,
    #[property(override_interface = gtk::Scrollable, get, set)]
    vscroll_policy: Cell<gtk::ScrollablePolicy>,

    pub(super) session: RefCell<Option<Session>>,
    pub(super) source: RefCell<Option<SessionView>>,
    wake: RefCell<Option<glib::JoinHandle<()>>>,
    pub(super) theme: Cell<Theme>,
    pub(super) font: RefCell<pango::FontDescription>,
    pub(super) metrics: Cell<CellMetrics>,
    measured_scale: Cell<f64>,
    pub(super) grid: Cell<(u16, u16)>,
    pub(super) scene: RefCell<Scene>,
    rows: RefCell<HashMap<(u32, [u64; 2]), gsk::RenderNode>>,
    glyphs: RefCell<GlyphCache>,
    refresh_wanted: Cell<bool>,
    ticking: Cell<bool>,
    pub(super) im: OnceCell<gtk::IMMulticontext>,
    pub(super) preedit: RefCell<Option<Preedit>>,
    pub(super) right: Cell<RightSide>,
    pub(super) focused: Cell<bool>,
    pub(super) anchor: Cell<Option<CellPoint>>,
    pub(super) held: Cell<Option<MouseButton>>,
    pub(super) pointer: Cell<Option<(f64, f64)>>,
    pub(super) handlers: RefCell<Handlers>,
    pub(super) a11y: A11yState,
    syncing: Cell<bool>,
    scrollbar: Cell<Scrollbar>,
    adjustment_handler: RefCell<Option<(gtk::Adjustment, glib::SignalHandlerId)>>,
    surface_handler: RefCell<Option<(gdk::Surface, glib::SignalHandlerId)>>,
}

impl Default for TerminalView {
    fn default() -> Self {
        Self {
            hadjustment: RefCell::default(),
            vadjustment: RefCell::default(),
            hscroll_policy: Cell::new(gtk::ScrollablePolicy::Minimum),
            vscroll_policy: Cell::new(gtk::ScrollablePolicy::Minimum),
            session: RefCell::default(),
            source: RefCell::default(),
            wake: RefCell::default(),
            theme: Cell::new(Theme::default()),
            font: RefCell::new(pango::FontDescription::from_string("Monospace 11")),
            metrics: Cell::default(),
            measured_scale: Cell::new(0.0),
            grid: Cell::new((80, 24)),
            scene: RefCell::default(),
            rows: RefCell::default(),
            glyphs: RefCell::default(),
            refresh_wanted: Cell::default(),
            ticking: Cell::default(),
            im: OnceCell::new(),
            preedit: RefCell::default(),
            right: Cell::default(),
            focused: Cell::default(),
            anchor: Cell::default(),
            held: Cell::default(),
            pointer: Cell::default(),
            handlers: RefCell::default(),
            a11y: A11yState::default(),
            syncing: Cell::default(),
            scrollbar: Cell::default(),
            adjustment_handler: RefCell::default(),
            surface_handler: RefCell::default(),
        }
    }
}

#[glib::object_subclass]
impl ObjectSubclass for TerminalView {
    const NAME: &'static str = "TableProTerminalView";
    type Type = super::TerminalView;
    type ParentType = gtk::Widget;
    type Interfaces = (gtk::Scrollable, gtk::AccessibleText);

    fn class_init(klass: &mut Self::Class) {
        klass.set_css_name("tp-terminal");
        klass.set_accessible_role(gtk::AccessibleRole::Terminal);
    }
}

#[glib::derived_properties]
impl ObjectImpl for TerminalView {
    fn constructed(&self) {
        self.parent_constructed();
        let view = self.obj();
        view.set_focusable(true);
        view.set_focus_on_click(true);
        view.set_overflow(gtk::Overflow::Hidden);
        view.set_hexpand(true);
        view.set_vexpand(true);
        view.set_cursor_from_name(Some("text"));
        view.update_property(&[
            gtk::accessible::Property::MultiLine(true),
            gtk::accessible::Property::HasPopup(true),
            gtk::accessible::Property::Label(&crate::i18n::gettext("Terminal")),
        ]);
        input::install(&view);
        crate::application::key_yield::yield_window_keys(&*view);
        let weak = view.downgrade();
        view.connect_scale_factor_notify(move |_| {
            if let Some(view) = weak.upgrade() {
                view.imp().remeasure();
            }
        });
    }

    fn dispose(&self) {
        if let Some(handle) = self.wake.take() {
            handle.abort();
        }
        if let Some((adjustment, handler)) = self.adjustment_handler.take() {
            adjustment.disconnect(handler);
        }
        self.handlers.take();
        self.source.take();
        if let Some(session) = self.session.take() {
            session.close();
            drop_off_thread(session);
        }
    }
}

impl WidgetImpl for TerminalView {
    fn realize(&self) {
        self.parent_realize();
        // A fractional scale, such as 125%, changes the surface's scale and can leave the integer factor as it was.
        if let Some(surface) = self.obj().native().and_then(|native| native.surface()) {
            let weak = self.obj().downgrade();
            let handler = surface.connect_scale_notify(move |_| {
                if let Some(view) = weak.upgrade() {
                    view.imp().remeasure();
                }
            });
            self.surface_handler.replace(Some((surface, handler)));
        }
        self.remeasure();
    }

    fn unrealize(&self) {
        if let Some((surface, handler)) = self.surface_handler.take() {
            surface.disconnect(handler);
        }
        self.parent_unrealize();
    }

    fn map(&self) {
        self.parent_map();
        if self.refresh_wanted.get() {
            self.schedule_refresh();
        }
    }

    fn measure(&self, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
        let metrics = self.metrics.get();
        let (cell, natural) = match orientation {
            gtk::Orientation::Horizontal => (metrics.width, 80.0),
            _ => (metrics.height, 24.0),
        };
        let edges = 2.0 * PADDING;
        (
            (cell * 2.0 + edges).ceil() as i32,
            (cell * natural + edges).ceil() as i32,
            -1,
            -1,
        )
    }

    fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
        self.parent_size_allocate(width, height, baseline);
        let metrics = self.metrics.get();
        let fit =
            |extent: i32, cell: f64| ((f64::from(extent) / cell).floor() as i64).clamp(1, i64::from(u16::MAX)) as u16;
        let inner = |extent: i32| extent - (2.0 * PADDING) as i32;
        let grid = (fit(inner(width), metrics.width), fit(inner(height), metrics.height));
        if grid != self.grid.get() {
            self.grid.set(grid);
            self.resize_session();
        }
    }

    fn snapshot(&self, snapshot: &gtk::Snapshot) {
        let view = self.obj();
        let scene = self.scene.borrow();
        let metrics = self.metrics.get();
        let background = if scene.cols == 0 {
            self.theme.get().background.rgba()
        } else {
            scene.background
        };
        let (width, height) = (f64::from(view.width()), f64::from(view.height()));
        snapshot.append_color(&render::rgba(background | 0xff), &render::rect(0.0, 0.0, width, height));
        snapshot.save();
        snapshot.translate(&graphene::Point::new(PADDING as f32, PADDING as f32));
        self.draw_scene(snapshot, &scene, metrics);
        snapshot.restore();
    }
}

impl TerminalView {
    fn draw_scene(&self, snapshot: &gtk::Snapshot, scene: &Scene, metrics: CellMetrics) {
        for (y, line) in scene.lines.iter().enumerate() {
            let Some(line) = line else {
                continue;
            };
            snapshot.save();
            snapshot.translate(&graphene::Point::new(0.0, (metrics.height * y as f64) as f32));
            snapshot.append_node(line);
            snapshot.restore();
        }
        for (rect, color) in &scene.overlays {
            snapshot.append_color(color, rect);
        }
        if let Some(preedit) = self.preedit.borrow().as_ref() {
            if let Some((x, y)) = scene.cursor_cell {
                self.draw_preedit(snapshot, preedit, x, y, scene);
            }
            return;
        }
        if let Some(cursor) = &scene.cursor {
            for rect in &cursor.rects {
                snapshot.append_color(&cursor.color, rect);
            }
            if let Some(text) = &cursor.text {
                snapshot.append_node(text);
            }
        }
    }
}

impl ScrollableImpl for TerminalView {}

impl TerminalView {
    fn set_hadjustment(&self, adjustment: Option<gtk::Adjustment>) {
        if let Some(adjustment) = &adjustment {
            adjustment.configure(0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        }
        self.hadjustment.replace(adjustment);
    }

    fn set_vadjustment(&self, adjustment: Option<gtk::Adjustment>) {
        if let Some((old, handler)) = self.adjustment_handler.take() {
            old.disconnect(handler);
        }
        if let Some(adjustment) = &adjustment {
            let weak = self.obj().downgrade();
            let handler = adjustment.connect_value_changed(move |adjustment| {
                if let Some(view) = weak.upgrade() {
                    view.imp().adjustment_moved(adjustment.value());
                }
            });
            self.adjustment_handler.replace(Some((adjustment.clone(), handler)));
        }
        self.vadjustment.replace(adjustment);
        self.sync_adjustment(self.scrollbar.get());
    }

    fn adjustment_moved(&self, value: f64) {
        if self.syncing.get() {
            return;
        }
        let Some(session) = self.session() else {
            return;
        };
        let row = value.round().max(0.0) as u64;
        if let Err(error) = session.scroll(ScrollTarget::Row(row)) {
            tracing::debug!(code = error.code(), "the terminal did not scroll");
        }
        // Once the program exited no Redraw follows, and the last screen still scrolls.
        self.schedule_refresh();
    }

    fn sync_adjustment(&self, bar: Scrollbar) {
        self.scrollbar.set(bar);
        let Some(adjustment) = self.vadjustment.borrow().clone() else {
            return;
        };
        let page = bar.len.max(1) as f64;
        let upper = (bar.total as f64).max(page);
        self.syncing.set(true);
        adjustment.configure(bar.offset as f64, 0.0, upper, 1.0, page, page);
        self.syncing.set(false);
    }

    pub(super) fn session(&self) -> Option<Session> {
        self.session.borrow().clone()
    }

    pub(super) fn notifier(&self) -> Notify {
        let (sender, mut receiver) = tokio::sync::mpsc::channel::<()>(1);
        let weak = self.obj().downgrade();
        let handle = glib::spawn_future_local(async move {
            while receiver.recv().await.is_some() {
                let Some(view) = weak.upgrade() else {
                    return;
                };
                view.imp().drain();
            }
        });
        if let Some(previous) = self.wake.replace(Some(handle)) {
            previous.abort();
        }
        // A full channel already holds a wake, and the drain it starts takes every event queued by then.
        Arc::new(move || {
            let _ = sender.try_send(());
        })
    }

    pub(super) fn attach(&self, session: Session) -> Result<(), tablepro_terminal::SessionError> {
        let source = session.open_view()?;
        if let Err(error) = session.set_theme(&self.theme.get()) {
            tracing::debug!(code = error.code(), "the terminal kept its colors");
        }
        self.session.replace(Some(session));
        self.source.replace(Some(source));
        self.rows.borrow_mut().clear();
        self.resize_session();
        // The session may have queued events before it was attached, and its wake is spent until a drain.
        self.drain();
        self.schedule_refresh();
        Ok(())
    }

    pub(super) fn detach(&self) -> Option<Session> {
        if let Some(handle) = self.wake.take() {
            handle.abort();
        }
        self.session.take()
    }

    fn drain(&self) {
        let Some(session) = self.session() else {
            return;
        };
        let view = self.obj();
        let mut redraw = false;
        for event in session.drain_events() {
            match event {
                SessionEvent::Redraw => redraw = true,
                other => {
                    if other == SessionEvent::Bell {
                        view.error_bell();
                    }
                    let handlers: Vec<_> = self.handlers.borrow().event.clone();
                    for handler in handlers {
                        handler(&view, &other);
                    }
                }
            }
        }
        if redraw {
            self.schedule_refresh();
        }
    }

    pub(super) fn schedule_refresh(&self) {
        self.refresh_wanted.set(true);
        let view = self.obj();
        if self.ticking.get() || !view.is_mapped() {
            return;
        }
        self.ticking.set(true);
        view.add_tick_callback(|view, _| {
            let imp = view.imp();
            imp.ticking.set(false);
            imp.refresh();
            glib::ControlFlow::Break
        });
    }

    // Fetches one frame, rebuilds the rows it marks dirty, and hands its text to the accessibility model.
    pub(super) fn refresh(&self) {
        self.refresh_wanted.set(false);
        let view = self.obj();
        let context = view.pango_context();
        let font = self.font.borrow().clone();
        let metrics = self.metrics.get();
        let focused = self.focused.get();
        let fetched = {
            let mut source = self.source.borrow_mut();
            let Some(source) = source.as_mut() else {
                return;
            };
            match source.fetch() {
                Ok(frame) => {
                    let mut glyphs = self.glyphs.borrow_mut();
                    let mut painter = Painter {
                        context: &context,
                        font: &font,
                        metrics,
                        glyphs: &mut glyphs,
                    };
                    let scene = self.build_scene(frame, &mut painter, focused);
                    Some((scene, frame.scrollbar, TextModel::from_frame(frame)))
                }
                Err(error) => {
                    tracing::debug!(code = error.code(), "no frame to draw");
                    None
                }
            }
        };
        let Some((scene, scrollbar, model)) = fetched else {
            return;
        };
        let cursor = scene.cursor_cell;
        self.scene.replace(scene);
        self.sync_adjustment(scrollbar);
        if let (Some((x, y)), Some(im)) = (cursor, self.im.get()) {
            let rect = gdk::Rectangle::new(
                (metrics.x(x) + PADDING) as i32,
                (metrics.y(u32::from(y)) + PADDING) as i32,
                metrics.width.ceil() as i32,
                metrics.height.ceil() as i32,
            );
            im.set_cursor_location(&rect);
        }
        self.a11y.update(&view, model);
        view.queue_draw();
    }

    fn build_scene(&self, frame: &Frame, painter: &mut Painter<'_>, focused: bool) -> Scene {
        let metrics = painter.metrics;
        let mut cache = self.rows.borrow_mut();
        let mut kept = HashMap::with_capacity(frame.row_data().len());
        let mut lines = Vec::with_capacity(usize::from(frame.rows));
        for (y, row) in frame.row_data().iter().enumerate() {
            let key = (frame.screen, row.id);
            let reused = (!frame.full_redraw && !row.dirty())
                .then(|| cache.get(&key).cloned())
                .flatten();
            let node = reused.or_else(|| painter.row(frame, u16::try_from(y).unwrap_or(u16::MAX)));
            if let Some(node) = &node {
                kept.insert(key, node.clone());
            }
            lines.push(node);
        }
        *cache = kept;
        drop(cache);
        let mut overlays = Vec::new();
        for (y, row) in frame.row_data().iter().enumerate() {
            let top = metrics.y(u32::try_from(y).unwrap_or(u32::MAX));
            if let Some((start, end)) = row.selection() {
                let start = f64::from(start);
                let end = f64::from(end.max(1));
                overlays.push((
                    render::rect(
                        start * metrics.width,
                        top,
                        (end - start) * metrics.width,
                        metrics.height,
                    ),
                    SELECTION,
                ));
            }
            let cells = frame.row_cells(u16::try_from(y).unwrap_or(u16::MAX));
            for (x, cell) in cells.iter().enumerate() {
                let color = if cell.flags & FrameCell::SEARCH_CURRENT != 0 {
                    SEARCH_CURRENT
                } else if cell.flags & FrameCell::SEARCH_MATCH != 0 {
                    SEARCH_MATCH
                } else {
                    continue;
                };
                let x = u16::try_from(x).unwrap_or(u16::MAX);
                overlays.push((
                    render::rect(
                        metrics.x(x),
                        top,
                        metrics.width * f64::from(cell.width.max(1)),
                        metrics.height,
                    ),
                    color,
                ));
            }
        }
        let cursor = frame.cursor;
        let cursor_cell = cursor.in_viewport.then_some((cursor.x, cursor.y));
        let scene_cursor = (cursor.visible && cursor.in_viewport).then(|| {
            let index = usize::from(cursor.y) * usize::from(frame.cols) + usize::from(cursor.x);
            let cell = frame.cells().get(index).copied().unwrap_or_default();
            let color = if cursor.color & 0xff == 0 {
                frame.foreground
            } else {
                cursor.color
            };
            let block = focused && cursor.style == tablepro_terminal::CursorStyle::Block;
            CursorScene {
                rects: render::cursor_rects(
                    cursor.style,
                    focused,
                    metrics,
                    cursor.x,
                    u32::from(cursor.y),
                    u16::from(cell.width.max(1)),
                ),
                color: render::rgba(color | 0xff),
                text: block
                    .then(|| painter.cell(frame, cursor.x, cursor.y, cell.bg | 0xff))
                    .flatten()
                    .and_then(|node| {
                        let placed = gtk::Snapshot::new();
                        placed.translate(&graphene::Point::new(0.0, metrics.y(u32::from(cursor.y)) as f32));
                        placed.append_node(&node);
                        placed.to_node()
                    }),
            }
        });
        Scene {
            background: frame.background,
            foreground: frame.foreground,
            cols: frame.cols,
            lines,
            overlays,
            cursor: scene_cursor,
            cursor_cell,
        }
    }

    fn draw_preedit(&self, snapshot: &gtk::Snapshot, preedit: &Preedit, x: u16, y: u16, scene: &Scene) {
        let metrics = self.metrics.get();
        let top = metrics.y(u32::from(y));
        let placed = input::preedit_cells(&preedit.text);
        let cells: u16 = placed.iter().map(|(_, _, width)| *width).sum();
        let left = metrics.x(x);
        snapshot.append_color(
            &render::rgba(scene.background | 0xff),
            &render::rect(left, top, metrics.width * f64::from(cells.max(1)), metrics.height),
        );
        let context = self.obj().pango_context();
        let font = self.font.borrow().clone();
        let mut glyphs = self.glyphs.borrow_mut();
        let mut painter = Painter {
            context: &context,
            font: &font,
            metrics,
            glyphs: &mut glyphs,
        };
        snapshot.save();
        snapshot.translate(&graphene::Point::new(0.0, top as f32));
        let mut column = x;
        for (text, _, width) in &placed {
            let at = column;
            column = column.saturating_add(*width);
            if let Some(node) = painter.text(text, at, *width, scene.foreground | 0xff) {
                snapshot.append_node(&node);
            }
        }
        snapshot.restore();
        let foreground = render::rgba(scene.foreground | 0xff);
        snapshot.append_color(
            &foreground,
            &render::rect(
                left,
                top + metrics.height - metrics.line,
                metrics.width * f64::from(cells),
                metrics.line,
            ),
        );
        let before: u16 = placed
            .iter()
            .filter(|(_, start, _)| *start < preedit.cursor)
            .map(|(_, _, width)| *width)
            .sum();
        snapshot.append_color(
            &foreground,
            &render::rect(
                left + metrics.width * f64::from(before),
                top,
                metrics.line * 2.0,
                metrics.height,
            ),
        );
    }

    pub(super) fn remeasure(&self) {
        let view = self.obj();
        let scale = self.scale();
        let metrics = CellMetrics::measure(&view.pango_context(), &self.font.borrow(), scale);
        // A move between fractional scales can keep the logical cell and still change its size in device pixels.
        let rescaled = (self.measured_scale.replace(scale) - scale).abs() > f64::EPSILON;
        if metrics != self.metrics.get() || rescaled {
            self.metrics.set(metrics);
            self.glyphs.borrow_mut().clear();
            self.rows.borrow_mut().clear();
            view.queue_resize();
            self.resize_session();
        }
        self.schedule_refresh();
    }

    pub(super) fn set_appearance(&self, theme: &Theme, font: &pango::FontDescription) {
        self.theme.set(*theme);
        self.font.replace(font.clone());
        self.glyphs.borrow_mut().clear();
        self.rows.borrow_mut().clear();
        if let Some(session) = self.session()
            && let Err(error) = session.set_theme(theme)
        {
            tracing::debug!(code = error.code(), "the terminal kept its colors");
        }
        self.metrics.set(CellMetrics::default());
        self.remeasure();
    }

    // The surface's own scale, fractional on a 125% or 150% display, where the widget's factor rounds up.
    pub(super) fn scale(&self) -> f64 {
        let view = self.obj();
        view.native()
            .and_then(|native| native.surface())
            .map_or_else(|| f64::from(view.scale_factor()), |surface| surface.scale())
    }

    pub(super) fn term_size(&self) -> TermSize {
        let (cols, rows) = self.grid.get();
        let (cell_width_px, cell_height_px) = self.metrics.get().device_px(self.scale());
        TermSize {
            cols,
            rows,
            cell_width_px,
            cell_height_px,
        }
    }

    // The grid reflows whether or not the program is still there to redraw it.
    fn resize_session(&self) {
        let Some(session) = self.session() else {
            return;
        };
        if let Err(error) = session.resize(self.term_size()) {
            tracing::debug!(code = error.code(), "the terminal kept its size");
        }
        self.schedule_refresh();
    }

    pub(super) fn surface(&self) -> SurfaceSize {
        let view = self.obj();
        let scale = self.scale();
        let (cell_width_px, cell_height_px) = self.metrics.get().device_px(scale);
        let px = |logical: i32| (f64::from(logical) * scale).round().max(0.0) as u32;
        SurfaceSize {
            width_px: px(view.width()),
            height_px: px(view.height()),
            cell_width_px,
            cell_height_px,
            padding_top_px: px(PADDING as i32),
            padding_bottom_px: px(PADDING as i32),
            padding_left_px: px(PADDING as i32),
            padding_right_px: px(PADDING as i32),
        }
    }

    pub(super) fn mouse_event(
        &self,
        action: MouseAction,
        button: Option<MouseButton>,
        x: f64,
        y: f64,
        state: gdk::ModifierType,
    ) -> MouseEvent {
        let scale = self.scale();
        MouseEvent {
            action,
            button,
            mods: super::keys::mods_of(state, self.right.get()),
            x_px: (x * scale) as f32,
            y_px: (y * scale) as f32,
        }
    }

    // The cell under a point in the view, clamped to the grid.
    pub(super) fn cell_at(&self, x: f64, y: f64) -> CellPoint {
        let metrics = self.metrics.get();
        let (cols, rows) = self.grid.get();
        let (x, y) = (x - PADDING, y - PADDING);
        let column = (x / metrics.width)
            .floor()
            .clamp(0.0, f64::from(cols.saturating_sub(1)));
        let row = (y / metrics.height)
            .floor()
            .clamp(0.0, f64::from(rows.saturating_sub(1)));
        CellPoint {
            x: column as u16,
            y: row as u32,
        }
    }

    pub(super) fn cell_rect(&self, at: CellPoint, width: u16) -> graphene::Rect {
        let metrics = self.metrics.get();
        render::rect(
            metrics.x(at.x) + PADDING,
            metrics.y(at.y) + PADDING,
            metrics.width * f64::from(width.max(1)),
            metrics.height,
        )
    }

    pub(super) fn emit_app_key(&self, key: AppKey) {
        let view = self.obj();
        let handlers: Vec<_> = self.handlers.borrow().app_key.clone();
        for handler in handlers {
            handler(&view, key);
        }
    }

    pub(super) fn emit_menu(&self, x: f64, y: f64) {
        let view = self.obj();
        let handlers: Vec<_> = self.handlers.borrow().menu.clone();
        for handler in handlers {
            handler(&view, x, y);
        }
    }

    pub(super) fn send_key(&self, event: &tablepro_terminal::KeyEvent) -> bool {
        let Some(session) = self.session() else {
            return false;
        };
        // A modifier alone sends nothing and leaves the view where the user scrolled it.
        let sent = session.key(event);
        if sent && event.action == KeyAction::Press {
            self.follow_input(&session);
        }
        sent
    }

    // A key, a committed text or a paste while the view looks at the scrollback brings the prompt back.
    pub(super) fn follow_input(&self, session: &Session) {
        let bar = self.scrollbar.get();
        if bar.offset + bar.len < bar.total {
            let _ = session.scroll(ScrollTarget::Bottom);
        }
    }
}

// Closing waits on threads and a grace; none of it belongs on the GTK thread.
pub(super) fn drop_off_thread(session: Session) {
    let spawned = std::thread::Builder::new()
        .name("tablepro-term-drop".to_owned())
        .spawn(move || drop(session));
    if let Err(error) = spawned {
        tracing::warn!(%error, "no thread to let the terminal go");
    }
}

mod options;
mod picker;
use options::Settings;
mod data;
mod draw;
mod gpu;
mod lists;
mod tcp;
mod web_apps;
use data::{command, files, number, Device, Monitor};
use gtk::{
    gdk, glib,
    prelude::*,
    Box as Flex, Button, DrawingArea, Label,
    Orientation::{Horizontal, Vertical},
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    time::{Duration, Instant},
};
thread_local! {
    static DRAIN: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
}
fn notify_ui(pending: &Arc<AtomicBool>) {
    if !pending.swap(true, Ordering::AcqRel) {
        let flag = pending.clone();
        glib::idle_add_once(move || {
            flag.store(false, Ordering::Release);
            DRAIN.with(|d| {
                if let Some(f) = d.borrow().as_ref() {
                    f();
                }
            });
        });
    }
}
fn label(s: &str, class: &str) -> Label {
    let l = Label::new(Some(s));
    l.set_xalign(0.);
    l.add_css_class(class);
    l
}
fn set_text(l: &Label, s: &str) {
    if l.text().as_str() != s {
        l.set_text(s);
    }
}
fn set_tooltip(w: &impl IsA<gtk::Widget>, s: Option<&str>) {
    if w.tooltip_text().as_deref() != s {
        w.set_tooltip_text(s);
    }
}
fn cut(l: &Label) {
    l.set_ellipsize(gtk::pango::EllipsizeMode::End);
    l.set_hexpand(true);
    l.set_max_width_chars(1);
}
fn icon(name: &'static str, size: i32) -> DrawingArea {
    let a = DrawingArea::builder()
        .content_width(size)
        .content_height(size)
        .valign(gtk::Align::Center)
        .halign(gtk::Align::Center)
        .build();
    a.set_draw_func(move |a, c, w, _| {
        let ink = if a
            .ancestor(Button::static_type())
            .is_some_and(|b| b.has_css_class("selected") && !b.has_css_class("device"))
        {
            0x151515
        } else {
            0xd4d4da
        };
        draw::icon(c, name, w, ink)
    });
    a
}
fn action(name: &'static str, tip: &str) -> Button {
    let b = Button::new();
    b.set_child(Some(&icon(name, 16)));
    b.set_tooltip_text(Some(tip));
    b
}
#[derive(Clone)]
struct RowUI {
    btn: Button,
    container: Flex,
    area: DrawingArea,
    enabled: gtk::Switch,
    swatch: gtk::MenuButton,
    name: String,
    title: Label,
    grip: DrawingArea,
    subtitle: Label,

    value: Label,
}
#[derive(Clone)]
struct Panel {
    root: Flex,
    devices: Rc<RefCell<Vec<Device>>>,
    active: Rc<Cell<usize>>,
    rows: Vec<RowUI>,
    title: Label,
    model: Label,
    extra: Label,
    signal: DrawingArea,
    signal_state: Rc<Cell<(u32, u32)>>,
    list: Flex,
    edit: Button,
    order: RefCell<Vec<usize>>,
    value: Label,
    graph: DrawingArea,
    stats: Vec<(Label, Label)>,
    status: Label,
    frame: Rc<Cell<draw::Frame>>,
    settings: Cell<Settings>,
}
fn preferences() -> std::path::PathBuf {
    glib::user_config_dir().join("mission-center-randy-lite/hidden")
}
impl Panel {
    fn new(mut devices: Vec<Device>, settings: Settings) -> Rc<Self> {
        let palette = picker::load();
        for d in &mut devices {
            if let Some(&ink) = palette.get(&d.id) {
                d.ink = ink
            }
        }
        let frame = Rc::new(Cell::new(draw::Frame {
            time: devices[0].stamp
                - if settings.smooth {
                    settings.seconds()
                } else {
                    0.
                },
            smooth: settings.smooth,
        }));
        let root = Flex::new(Horizontal, 0);
        let side = Flex::new(Vertical, 0);
        side.add_css_class("side");
        side.set_width_request(300);
        side.set_hexpand(false);
        let head = label("Dispositivos", "sidehead");
        let sidebar_bar = Flex::new(Horizontal, 2);
        head.set_hexpand(true);
        sidebar_bar.append(&head);
        let edit = action("pencil", "Editar dispositivos");
        edit.add_css_class("edit");
        edit.set_tooltip_text(Some(
            "Editar dispositivos · Arrastra para ordenar o usa los interruptores para ocultar",
        ));
        sidebar_bar.append(&edit);
        side.append(&sidebar_bar);
        let hidden = std::fs::read_to_string(preferences()).unwrap_or_default();
        let list = Flex::new(Vertical, 3);
        list.add_css_class("devices");
        let sc = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&list)
            .build();
        side.append(&sc);
        let status = label("", "status");
        side.append(&status);
        root.append(&side);
        let area = Flex::new(Vertical, 17);
        area.set_hexpand(true);
        area.add_css_class("content");
        root.append(&area);
        let header = gtk::CenterBox::new();
        let title = label("", "heading");
        let model = label("", "heading");
        model.set_xalign(0.5);
        model.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let value = label("", "heading");
        value.add_css_class("reading-main");
        header.set_start_widget(Some(&title));
        header.set_center_widget(Some(&model));
        header.set_end_widget(Some(&value));
        let extra = label("", "model");
        extra.set_xalign(0.5);
        let block = Flex::new(Vertical, 4);
        block.append(&header);
        block.append(&extra);
        area.append(&block);
        let graph = DrawingArea::builder()
            .hexpand(true)
            .vexpand(true)
            .content_height(335)
            .build();
        area.append(&graph);
        let stats_grid = gtk::Grid::builder()
            .column_homogeneous(true)
            .column_spacing(12)
            .row_spacing(14)
            .build();
        stats_grid.add_css_class("stats");
        area.append(&stats_grid);
        let mut stats = vec![];
        let signal = DrawingArea::builder()
            .content_width(21)
            .content_height(21)
            .visible(false)
            .valign(gtk::Align::Center)
            .build();
        let signal_state = Rc::new(Cell::new((0u32, data::NET)));
        let sig_st = signal_state.clone();
        signal.set_draw_func(move |_, c, _, _| {
            let (strength, ink) = sig_st.get();
            for j in 0..4 {
                draw::color(c, ink, if strength > j * 25 { 1. } else { 0.25 });
                c.set_line_width(3.);
                c.arc(10.5, 18., 1. + j as f64 * 4.5, -2.33, -0.81);
                let _ = c.stroke();
            }
        });
        for i in 0..8 {
            let group = Flex::new(Vertical, 3);
            let k = label("", "muted");
            let v = label("", "stat-value");
            cut(&v);
            group.append(&k);
            let line = Flex::new(Horizontal, 5);
            if i == 5 {
                line.append(&signal)
            }
            line.append(&v);
            group.append(&line);
            stats_grid.attach(&group, i % 4, i / 4, 1, 1);
            stats.push((k, v))
        }
        let active = Rc::new(Cell::new(0));
        let mut rows = vec![];
        let devices = Rc::new(RefCell::new(devices));
        for (i, d) in devices.borrow().iter().enumerate() {
            let btn = Button::new();
            let container = Flex::new(Horizontal, 9);
            container.add_css_class("device");
            btn.add_css_class("device-body");
            btn.set_hexpand(true);
            let row = Flex::new(Horizontal, 5);
            let grip = icon("grip", 16);
            grip.set_visible(false);
            grip.set_cursor_from_name(Some("grab"));
            container.append(&grip);
            container.append(&btn);
            let spark = DrawingArea::builder()
                .content_width(80)
                .content_height(58)
                .valign(gtk::Align::Center)
                .build();
            let dv = devices.clone();
            let f = frame.clone();
            spark.set_draw_func(move |_, c, w, h| draw::mini(c, w, h, &dv.borrow()[i], f.get()));
            row.append(&spark);
            let info = Flex::new(Vertical, 2);
            let top = Flex::new(Horizontal, 5);
            let name = if matches!(d.color, data::DISK | data::NET) {
                format!("{} ({})", d.title, d.id)
            } else {
                d.title.clone()
            };
            let title = label(&name, "device-name");
            cut(&title);
            title.set_hexpand(true);
            top.append(&title);
            let val = label("", "reading");
            cut(&val);
            let enabled = gtk::Switch::new();
            enabled.set_visible(false);
            enabled.set_active(!hidden.lines().any(|key| key == d.id));
            enabled.set_tooltip_text(Some("Mostrar dispositivo"));
            row.append(&info);
            enabled.set_valign(gtk::Align::Center);
            let swatch = picker::button(d);
            container.append(&swatch);
            container.append(&enabled);
            info.append(&top);
            let subtitle = label("", "muted");
            cut(&subtitle);
            info.append(&subtitle);
            info.append(&val);

            btn.set_child(Some(&row));
            list.append(&container);
            rows.push(RowUI {
                btn,
                container,
                area: spark,
                grip,
                enabled,
                swatch,
                name,
                title,
                subtitle,
                value: val,
            })
        }
        let dv = devices.clone();
        let idx = active.clone();
        let f = frame.clone();
        graph.set_draw_func(move |_, c, w, h| {
            let t = Instant::now();
            draw::detail(c, w as f64, h as f64, &dv.borrow()[idx.get()], f.get());
            if std::env::var_os("LITE_TRACE").is_some() {
                eprintln!("draw {:?}", t.elapsed())
            }
        });
        let saved =
            std::fs::read_to_string(preferences().with_file_name("order")).unwrap_or_default();
        let mut order: Vec<_> = (0..rows.len()).collect();
        order.sort_by_key(|&i| {
            saved
                .lines()
                .position(|id| id == devices.borrow()[i].id)
                .unwrap_or(usize::MAX)
        });
        let panel = Rc::new(Self {
            frame,
            settings: Cell::new(settings),
            extra,
            signal,
            signal_state,
            list,
            edit: edit.clone(),
            order: RefCell::new(order),
            root,
            devices,
            active,
            rows,
            title,
            model,
            value,
            graph,
            stats,
            status,
        });
        panel.arrange(false);
        panel.finish_edit(false);
        let weak = Rc::downgrade(&panel);
        let editing = Cell::new(false);
        edit.connect_clicked(move |button| {
            let Some(p) = weak.upgrade() else { return };
            let show = !editing.get();
            editing.set(show);
            button.set_child(Some(&icon(if show { "check" } else { "pencil" }, 16)));
            button.set_tooltip_text(Some(if show {
                "Guardar cambios"
            } else {
                "Editar dispositivos"
            }));
            for row in &p.rows {
                row.enabled.set_visible(show);
                row.grip.set_visible(show);
                row.swatch.set_visible(show);
                row.title.set_text(if show {
                    row.name.split(" (").next().unwrap_or(&row.name)
                } else {
                    &row.name
                });
                row.area.set_content_width(if show { 52 } else { 80 });

                row.container.set_visible(true);
            }
            if !show {
                p.finish_edit(true);
                p.render();
            }
        });
        for (i, r) in panel.rows.iter().enumerate() {
            let p = Rc::downgrade(&panel);
            let owner = p.clone();
            r.swatch.set_create_popup_func(move |b| {
                if let Some(panel) = owner.upgrade() {
                    picker::open(&panel, i, b)
                }
            });
            let src = gtk::DragSource::builder()
                .actions(gdk::DragAction::MOVE)
                .build();
            src.set_propagation_phase(gtk::PropagationPhase::Capture);
            let grip = r.grip.clone();
            let swatch = r.swatch.clone();
            src.connect_prepare(move |_, x, _| {
                (grip.is_visible() && x < swatch.allocation().x() as f64)
                    .then(|| gdk::ContentProvider::for_value(&(i as u32).to_value()))
            });
            let row = r.container.downgrade();
            src.connect_drag_begin(move |source, _| {
                if let Some(r) = row.upgrade() {
                    source.set_icon(Some(&gtk::WidgetPaintable::new(Some(&r))), 20, 30)
                }
            });
            r.container.add_controller(src);
            let drop = gtk::DropTarget::new(u32::static_type(), gdk::DragAction::MOVE);
            let panel = p.clone();
            drop.connect_drop(move |_, v, _, _| {
                let (Some(p), Ok(from)) = (panel.upgrade(), v.get::<u32>()) else {
                    return false;
                };
                if !p.rows[i].grip.is_visible() {
                    return false;
                }
                p.move_row(from as usize, i)
            });
            r.container.add_controller(drop);
            r.btn.connect_clicked(move |_| {
                if let Some(p) = p.upgrade() {
                    let sw = &p.rows[i].enabled;
                    if sw.is_visible() {
                        sw.set_active(!sw.is_active());
                        return;
                    }
                    p.active.set(i);
                    p.render()
                }
            });
        }
        panel.render();
        panel.set_status(false);
        panel
    }
    fn arrange(&self, save: bool) {
        let order = self.order.borrow();
        let mut prev = None;
        for &i in order.iter() {
            self.list.reorder_child_after(&self.rows[i].container, prev);
            prev = Some(&self.rows[i].container);
        }
        if save {
            let path = preferences().with_file_name("order");
            let data = self.devices.borrow();
            let ids = order
                .iter()
                .map(|&i| data[i].id.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            if let Err(e) = std::fs::create_dir_all(path.parent().unwrap())
                .and_then(|_| std::fs::write(path, ids))
            {
                eprintln!("Orden: {e}")
            }
        }
    }
    fn move_row(&self, from: usize, to: usize) -> bool {
        let mut order = self.order.borrow_mut();
        let pos = |id| order.iter().position(|&x| x == id);
        let (Some(a), Some(b)) = (pos(from), pos(to)) else {
            return false;
        };
        order.remove(a);
        order.insert(b, from);
        drop(order);
        self.arrange(true);
        true
    }
    fn finish_edit(&self, save: bool) {
        let first = self
            .order
            .borrow()
            .iter()
            .copied()
            .find(|&i| self.rows[i].enabled.is_active())
            .unwrap_or(0);
        self.rows[first].enabled.set_active(true);
        if !self.rows[self.active.get()].enabled.is_active() {
            self.active.set(first);
        }
        let mut hidden = String::new();
        for (r, d) in self.rows.iter().zip(self.devices.borrow().iter()) {
            r.container.set_visible(r.enabled.is_active());
            if !r.enabled.is_active() {
                hidden.push_str(&d.id);
                hidden.push('\n');
            }
        }
        if save {
            let file = preferences();
            if let Err(e) = std::fs::create_dir_all(file.parent().unwrap())
                .and_then(|_| std::fs::write(&file, hidden))
            {
                eprintln!("Preferencias: {e}");
            }
        }
    }
    fn set_status(&self, paused: bool) {
        let opt = self.settings.get();
        let (color, state) = if paused {
            ("eac076", "En pausa")
        } else {
            ("50ce96", "En vivo")
        };
        self.status.set_markup(&format!(
            "<span foreground='#{color}'>●</span>   {state}   ·   {}{}",
            opt.label(),
            if opt.smooth { "   ·   Suavizado" } else { "" }
        ));
    }
    fn advance(&self) {
        let opt = self.settings.get();
        let end = self.devices.borrow()[0].stamp;
        let time = if opt.smooth {
            (data::clock() - opt.seconds())
                .min(end)
                .max(self.frame.get().time)
        } else {
            end
        };
        self.frame.set(draw::Frame {
            time,
            smooth: opt.smooth,
        });
    }
    fn render(&self) {
        let idx = self.active.get();
        let devs = self.devices.borrow();
        for (i, (r, d)) in self.rows.iter().zip(devs.iter()).enumerate() {
            if i == idx {
                r.container.add_css_class("selected")
            } else {
                r.container.remove_css_class("selected")
            }
            let field = |name: &str| {
                d.fields
                    .iter()
                    .find(|x| x.0 == name)
                    .map(|x| x.1.as_str())
                    .unwrap_or("—")
            };
            let online = d.color == data::NET && d.value != "Sin conexión";

            if online {
                set_text(&r.subtitle, &format!("↑  {}", field("Subida")));
                set_text(&r.value, &format!("↓  {}", field("Descarga")));
            } else {
                set_text(
                    &r.subtitle,
                    if d.color == data::NET {
                        "Interfaz inactiva"
                    } else {
                        &d.sub
                    },
                );
                let t = field("Temperatura");
                if t != "—" {
                    set_text(&r.value, &format!("{}  ({t})", d.value));
                } else {
                    set_text(&r.value, &d.value);
                }
            }
            let tip = format!("{}  ·  {}", d.title, d.model);
            set_tooltip(&r.btn, Some(&tip));
            r.area.queue_draw();
        }
        let d = &devs[idx];
        set_text(&self.title, &d.title);
        set_text(&self.model, &d.model);
        set_tooltip(&self.model, Some(&d.model));
        self.extra.set_visible(!d.extra.is_empty());
        set_text(&self.extra, &d.extra);
        let is_wifi = d.title == "Wi-Fi";
        self.signal.set_visible(is_wifi);
        if is_wifi {
            let next = (d.net_strength(), d.ink);
            if self.signal_state.replace(next) != next {
                self.signal.queue_draw();
            }
        }

        set_text(&self.value, &d.value);
        for (i, (k, v)) in self.stats.iter().enumerate() {
            let data = d.fields.get(i);
            set_text(k, data.map(|p| p.0).unwrap_or(""));
            let val = data.map(|p| p.1.as_str()).unwrap_or("");
            set_text(v, val);
            set_tooltip(v, data.map(|p| p.1.as_str()));
        }
        self.graph.queue_draw();
    }
}
enum Update {
    Dev(Vec<Device>),
    List(usize, Vec<lists::Row>),
}
fn worker(
    mut monitor: Monitor,
    tx: mpsc::Sender<Update>,
    wake: Arc<AtomicBool>,
    rx: mpsc::Receiver<(usize, u64)>,
    mut ms: u64,
) {
    let mut tracker = lists::Tracker::default();
    let mut gpu = gpu::Sampler::default();
    let mut page = 0;
    let mut count = 0;
    let mut next = Instant::now();

    loop {
        let command = if page == 3 {
            rx.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected)
        } else {
            rx.recv_timeout(next.saturating_duration_since(Instant::now()))
        };
        match command {
            Ok((p, interval)) => {
                if ms != interval || page == 3 {
                    ms = interval;
                    next = Instant::now() + Duration::from_millis(ms);
                }
                page = p;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
            Err(_) => (),
        };
        if page == 3 {
            continue;
        }
        if Instant::now() >= next || count == 0 {
            next = Instant::now() + Duration::from_millis(ms);
            let g = gpu.sample();
            monitor.update(Some(&g), count == 0);
            if tx.send(Update::Dev(monitor.devices.clone())).is_err() {
                break;
            }
            notify_ui(&wake);
            count += 1;
        }
        if page == 1 {
            if tx
                .send(Update::List(1, tracker.processes(gpu.nvidia.as_ref())))
                .is_err()
            {
                break;
            }
            notify_ui(&wake);
        }
        if page == 2 {
            if tx.send(Update::List(2, lists::services())).is_err() {
                break;
            }
            notify_ui(&wake);
        }
    }
}
struct UI {
    panel: Rc<Panel>,
    stack: gtk::Stack,
    tabs: Vec<Button>,
    tables: RefCell<[Option<lists::Table>; 2]>,
    mode: Cell<usize>,
    paused: Cell<bool>,
    pause: Button,
    tx: mpsc::Sender<(usize, u64)>,
    tick: RefCell<Option<gtk::TickCallbackId>>,
}
impl UI {
    fn sync_tick(self: &Rc<Self>) {
        let want = self.mode.get() == 0 && !self.paused.get() && self.panel.settings.get().smooth;
        if want {
            if self.tick.borrow().is_some() {
                return;
            }
            let weak = Rc::downgrade(self);
            let last = Cell::new(0.);
            let mini = Cell::new(0.);
            let id = self.panel.graph.add_tick_callback(move |graph, _| {
                let Some(u) = weak.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                let now = data::clock();
                if now - last.get() >= 0.058 {
                    last.set(now);
                    let prev = u.panel.frame.get().time;
                    u.panel.advance();
                    if prev != u.panel.frame.get().time {
                        graph.queue_draw();
                        if now - mini.get() >= 0.19 {
                            mini.set(now);
                            for r in &u.panel.rows {
                                if r.container.is_visible() {
                                    r.area.queue_draw()
                                }
                            }
                        }
                    }
                }
                glib::ControlFlow::Continue
            });
            *self.tick.borrow_mut() = Some(id);
        } else if let Some(id) = self.tick.borrow_mut().take() {
            id.remove();
        }
    }
    fn apply(self: &Rc<Self>, opt: Settings) {
        let old = self.panel.settings.replace(opt);
        opt.save();
        if old.ms != opt.ms {
            let _ = self.tx.send((
                if self.paused.get() {
                    3
                } else {
                    self.mode.get()
                },
                opt.ms,
            ));
        }
        self.panel.set_status(self.paused.get());
        self.sync_tick();
        if !self.paused.get() {
            self.panel.advance();
            self.panel.render()
        }
    }

    fn select(self: &Rc<Self>, i: usize) {
        if self.mode.get() == i {
            return;
        }
        if i > 0 && self.tables.borrow()[i - 1].is_none() {
            let t = lists::Table::new(i == 2, self.panel.devices.clone());
            self.stack.add_named(&t.root, Some(&i.to_string()));
            self.tables.borrow_mut()[i - 1] = Some(t);
        }
        self.mode.set(i);
        for (j, b) in self.tabs.iter().enumerate() {
            if i == j {
                b.add_css_class("selected")
            } else {
                b.remove_css_class("selected")
            }
            if let Some(icon) = b.child().and_then(|child| child.first_child()) {
                icon.queue_draw();
            }
            b.queue_draw()
        }
        self.stack.set_visible_child_name(&i.to_string());
        if i == 0 {
            self.panel.render();
        }
        if self.paused.get() {
            self.toggle()
        } else {
            self.sync_tick();
            let _ = self.tx.send((i, self.panel.settings.get().ms));
        }
    }
    fn toggle(self: &Rc<Self>) {
        let v = !self.paused.get();
        self.paused.set(v);
        self.panel.set_status(v);
        self.sync_tick();
        self.pause
            .set_child(Some(&icon(if v { "play" } else { "pause" }, 16)));
        self.pause.set_tooltip_text(Some(if v {
            "Reanudar (Espacio)"
        } else {
            "Pausar (Espacio)"
        }));
        if v {
            self.pause.add_css_class("paused")
        } else {
            self.pause.remove_css_class("paused")
        }
        let _ = self.tx.send((
            if v { 3 } else { self.mode.get() },
            self.panel.settings.get().ms,
        ));
    }
}
fn snapshot(win: &gtk::Window, widget: &gtk::Widget, path: &str) -> bool {
    let w = widget.width();
    let h = widget.height();
    let snap = gtk::Snapshot::new();
    let paint = gtk::WidgetPaintable::new(Some(widget));
    paint.snapshot(&snap, w as f64, h as f64);
    if let Some(node) = snap.to_node() {
        let renderer = win.renderer().unwrap();
        let texture = renderer.render_texture(
            &node,
            Some(&gtk::graphene::Rect::new(0., 0., w as f32, h as f32)),
        );
        texture.save_to_png(path).unwrap();
        println!("Captura {path} {w}x{h}");
        return true;
    }
    false
}
fn main() {
    let t = Instant::now();
    let args: Vec<_> = std::env::args().collect();
    let bench = args.iter().any(|s| s == "--bench");
    let check = args.iter().any(|s| s == "--check");
    if std::env::var_os("GSK_RENDERER").is_none() {
        std::env::set_var("GSK_RENDERER", "cairo")
    }
    glib::set_prgname(Some("mission-center-randy-lite"));
    glib::set_application_name("Mission Center Randy Lite");
    let trace = move |s: &str| {
        if std::env::var_os("LITE_TRACE").is_some() {
            eprintln!("{s} {:?}", t.elapsed())
        }
    };
    let loader = std::thread::spawn(move || {
        let m = Monitor::new();
        trace("data");
        m
    });
    gtk::init().expect("Se necesita una sesión gráfica");
    trace("init");
    let css = gtk::CssProvider::new();
    css.load_from_data(include_str!("style.css"));
    gtk::style_context_add_provider_for_display(
        &gdk::Display::default().unwrap(),
        &css,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
    let win = gtk::Window::builder()
        .title("Mission Center Randy Lite")
        .default_width(1200)
        .default_height(900)
        .build();
    win.set_size_request(835, 602);
    let main = glib::MainLoop::new(None, false);
    let top = gtk::CenterBox::new();
    top.add_css_class("bar");
    let brand = Flex::new(Horizontal, 8);
    win.set_icon_name(Some("mission-center-randy-lite"));
    let logo = gtk::gdk_pixbuf::PixbufLoader::with_type("svg")
        .ok()
        .and_then(|loader| {
            loader.set_size(26, 26);
            loader
                .write(include_bytes!("../mission-center-randy-lite.svg"))
                .ok()?;
            loader.close().ok()?;
            loader.pixbuf()
        });
    let mark = match logo {
        Some(p) => gtk::Image::from_pixbuf(Some(&p)),
        None => gtk::Image::from_icon_name("mission-center-randy-lite"),
    };
    mark.set_pixel_size(26);
    brand.append(&mark);
    brand.append(&label("Mission Center", "brand"));
    let badge = label("Lite", "lite");
    badge.set_valign(gtk::Align::Center);
    brand.append(&badge);
    top.set_start_widget(Some(&brand));
    let modes = Flex::new(Horizontal, 2);
    modes.add_css_class("modes");
    let mut tabs = vec![];
    for (idx, (name, title)) in [
        ("pulse", "Rendimiento"),
        ("apps", "Aplicaciones"),
        ("services", "Servicios"),
    ]
    .into_iter()
    .enumerate()
    {
        let b = Button::new();
        let group = Flex::new(Horizontal, 7);
        group.append(&icon(name, 16));
        group.append(&Label::new(Some(title)));
        b.set_child(Some(&group));
        b.set_tooltip_text(Some(&format!("{title} (Ctrl+{})", idx + 1)));
        modes.append(&b);
        tabs.push(b)
    }
    top.set_center_widget(Some(&modes));
    let end = Flex::new(Horizontal, 4);
    let menu = gtk::MenuButton::new();
    menu.set_tooltip_text(Some("Opciones de actualización"));
    menu.set_property("child", icon("options", 18));
    end.append(&menu);
    let pause = action("pause", "Pausar (Espacio)");
    let min = action("min", "Minimizar");
    let max = action("max", "Maximizar o restaurar");
    let close = action("close", "Cerrar (Esc)");
    close.add_css_class("close");
    pause.set_margin_end(7);
    for b in [&pause, &min, &max, &close] {
        end.append(b)
    }
    top.set_end_widget(Some(&end));
    let handle = gtk::WindowHandle::new();
    handle.set_child(Some(&top));
    win.set_titlebar(Some(&handle));
    let stack = gtk::Stack::new();
    stack.set_hhomogeneous(false);
    stack.set_vhomogeneous(false);
    win.set_child(Some(&stack));
    trace("title");
    let monitor = loader.join().unwrap();
    trace("ready");
    let settings = Settings::load();
    let panel = Panel::new(monitor.devices.clone(), settings);
    stack.add_named(&panel.root, Some("0"));
    trace("panel");
    let (tx, rx) = mpsc::channel();
    let (send, recv) = mpsc::channel();
    let ui = Rc::new(UI {
        panel,
        stack,
        tabs,
        tables: RefCell::new([None, None]),
        mode: Cell::new(0),
        paused: Cell::new(false),
        pause,
        tx,
        tick: RefCell::new(None),
    });
    options::menu(&ui, &menu);
    ui.sync_tick();
    ui.tabs[0].add_css_class("selected");
    for (i, b) in ui.tabs.iter().enumerate() {
        let weak = Rc::downgrade(&ui);
        b.connect_clicked(move |_| {
            if let Some(u) = weak.upgrade() {
                u.select(i)
            }
        });
    }
    let weak = Rc::downgrade(&ui);
    ui.pause.connect_clicked(move |_| {
        if let Some(u) = weak.upgrade() {
            u.toggle()
        }
    });
    let x = win.downgrade();
    min.connect_clicked(move |_| {
        if let Some(w) = x.upgrade() {
            w.minimize()
        }
    });
    let x = win.downgrade();
    max.connect_clicked(move |_| {
        if let Some(w) = x.upgrade() {
            if w.is_maximized() {
                w.unmaximize()
            } else {
                w.maximize()
            }
        }
    });
    let x = win.downgrade();
    close.connect_clicked(move |_| {
        if let Some(w) = x.upgrade() {
            w.close()
        }
    });
    let keys = gtk::EventControllerKey::new();
    let weak = Rc::downgrade(&ui);
    let x = win.downgrade();
    let options = menu.downgrade();
    keys.connect_key_pressed(move |_, k, _, mods| {
        if options
            .upgrade()
            .and_then(|m| m.popover())
            .is_some_and(|pop| pop.is_visible())
        {
            return glib::Propagation::Proceed;
        }
        if let (Some(u), Some(w)) = (weak.upgrade(), x.upgrade()) {
            if u.tables
                .borrow()
                .iter()
                .flatten()
                .any(|t| t.context().is_some())
            {
                return glib::Propagation::Proceed;
            }
            if u.panel
                .rows
                .iter()
                .any(|r| r.swatch.popover().is_some_and(|pop| pop.is_visible()))
            {
                return glib::Propagation::Proceed;
            }
            let entry = u
                .mode
                .get()
                .checked_sub(1)
                .and_then(|i| u.tables.borrow()[i].as_ref().map(|t| t.entry.clone()));
            let typing = entry.as_ref().is_some_and(|e| {
                e.has_focus()
                    || gtk::prelude::GtkWindowExt::focus(&w).is_some_and(|f| f.is_ancestor(e))
            });
            if mods.contains(gdk::ModifierType::CONTROL_MASK) {
                if let Some(i) = [gdk::Key::_1, gdk::Key::_2, gdk::Key::_3]
                    .iter()
                    .position(|x| *x == k)
                {
                    u.select(i);
                    return glib::Propagation::Stop;
                }
                if k == gdk::Key::f {
                    if let Some(e) = entry.as_ref() {
                        e.grab_focus();
                        return glib::Propagation::Stop;
                    }
                }
            }
            if k == gdk::Key::Escape {
                if typing {
                    entry.unwrap().set_text("");
                    u.tabs[u.mode.get()].grab_focus();
                } else {
                    w.close()
                }
                return glib::Propagation::Stop;
            }
            if k == gdk::Key::space && !typing {
                u.toggle();
                return glib::Propagation::Stop;
            }
        }
        glib::Propagation::Proceed
    });
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    win.add_controller(keys);
    let lp = main.clone();
    win.connect_close_request(move |_| {
        DRAIN.with(|d| *d.borrow_mut() = None);
        lp.quit();
        glib::Propagation::Proceed
    });
    let weak = Rc::downgrade(&ui);
    DRAIN.with(|d| {
        *d.borrow_mut() = Some(Box::new(move || {
            let Some(u) = weak.upgrade() else { return };
            while let Ok(msg) = recv.try_recv() {
                if u.paused.get() {
                    continue;
                }
                match msg {
                    Update::Dev(mut d) => {
                        for (new, old) in d.iter_mut().zip(u.panel.devices.borrow().iter()) {
                            if new.id == old.id {
                                new.ink = old.ink
                            }
                        }
                        if check {
                            println!("Muestra {:.3}", d[0].stamp)
                        }
                        u.panel.devices.replace(d);
                        u.panel.advance();
                        if u.mode.get() == 0 {
                            u.panel.render()
                        }
                    }
                    Update::List(i, rows) => {
                        if let Some(tab) = &u.tables.borrow()[i - 1] {
                            tab.fill(rows)
                        }
                    }
                }
            }
        }));
    });
    let wake = Arc::new(AtomicBool::new(false));
    let weak = Rc::downgrade(&ui);
    let pending = Rc::new(RefCell::new(Some((monitor, send, wake, rx))));
    win.connect_realize(move |w| {
        let pending = pending.clone();
        let x = w.downgrade();
        let weak = weak.clone();
        let first = Cell::new(true);
        w.frame_clock().unwrap().connect_after_paint(move |_| {
            if !first.replace(false) {
                return;
            }
            if let Some((monitor, send, wake, rx)) = pending.take() {
                glib::idle_add_local_once(move || {
                    std::thread::spawn(move || worker(monitor, send, wake, rx, settings.ms));
                });
            }
            if bench || check {
                let n = weak.upgrade().unwrap().panel.devices.borrow()[0].lines[0].len();
                println!(
                    "Primer cuadro {:.2} ms · {} muestras CPU",
                    t.elapsed().as_secs_f64() * 1000.,
                    n
                );
                if bench {
                    let x = x.clone();
                    glib::idle_add_local_once(move || {
                        if let Some(w) = x.upgrade() {
                            w.close()
                        }
                    });
                }
            }
        });
    });
    if let Some(p) = args
        .iter()
        .position(|s| s == "--preview")
        .and_then(|i| args.get(i + 1))
    {
        let path = p.clone();
        if let Some(i) = args
            .iter()
            .position(|s| s == "--tab")
            .and_then(|i| args.get(i + 1))
            .and_then(|s| s.parse::<usize>().ok())
            .filter(|i| *i < 3)
        {
            ui.select(i);
        }
        if let Some(i) = args
            .iter()
            .position(|s| s == "--device")
            .and_then(|i| args.get(i + 1))
            .and_then(|s| s.parse::<usize>().ok())
            .filter(|i| *i < ui.panel.rows.len())
        {
            ui.panel.rows[i].btn.emit_clicked();
        }
        let context = args.iter().any(|x| x == "--context");
        let tables = ui.clone();
        let picker = args.iter().any(|x| x == "--picker");
        if picker || args.iter().any(|x| x == "--edit") {
            ui.panel.edit.emit_clicked();
        }
        let b = ui.panel.rows[ui.panel.active.get()].swatch.clone();
        if picker {
            let b = b.clone();
            glib::timeout_add_local_once(Duration::from_millis(400), move || b.popup());
        }
        let w = win.clone();
        let start = Instant::now();
        glib::timeout_add_local(Duration::from_millis(150), move || {
            let widget: gtk::Widget = if context {
                tables
                    .tables
                    .borrow()
                    .iter()
                    .flatten()
                    .find_map(|t| t.context())
                    .map(|p| p.upcast())
                    .unwrap_or_else(|| w.clone().upcast())
            } else if picker {
                b.popover()
                    .map(|p| p.upcast())
                    .unwrap_or_else(|| w.clone().upcast())
            } else {
                w.clone().upcast()
            };
            if start.elapsed().as_secs_f64() > 2.5 && snapshot(&w, &widget, &path) {
                w.close();
                return glib::ControlFlow::Break;
            }
            if start.elapsed().as_secs() > 7 {
                eprintln!("No se pudo capturar la ventana");
                w.close();
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
    }
    if check {
        for (ms, i) in [(1300, 1), (3300, 2), (4950, 0)] {
            let u = ui.clone();
            glib::timeout_add_local_once(Duration::from_millis(ms), move || {
                u.tabs[i].emit_clicked();
            });
        }
        let u = ui.clone();
        let w = win.clone();
        glib::timeout_add_local_once(Duration::from_millis(5300), move || {
            for row in &u.panel.rows {
                row.btn.emit_clicked()
            }
            u.pause.emit_clicked();
            assert!(u.paused.get());
            assert!(u.tick.borrow().is_none());
            u.pause.emit_clicked();
            assert!(!u.paused.get());
            assert_eq!(u.tick.borrow().is_some(), u.panel.settings.get().smooth);
            for t in u.tables.borrow().iter().flatten() {
                t.verify_total();
                t.entry.set_text("system");
                t.verify_total();
                t.entry.set_text("");
                println!("Lista: {}", t.total());
                assert!(t.total() > 0)
            }
            println!("OK: {} dispositivos", u.panel.rows.len());
            w.close()
        });
    }
    trace("present");
    if std::env::var_os("LITE_TRACE").is_some() {
        win.connect_map(move |w| {
            trace("map");
            let clock = w.frame_clock().unwrap();
            clock.connect_before_paint(move |_| trace("before"));
            clock.connect_paint(move |_| trace("paint"));
        });
    }
    win.present();
    trace("mapped");
    main.run();
    trace("closed");
}

#[cfg(test)]
mod perf_bench {
    use super::*;
    use std::time::Instant;

    fn fmt_us(d: Duration) -> String {
        let us = d.as_secs_f64() * 1e6;
        if us >= 1000.0 {
            format!("{:.2} ms", us / 1000.0)
        } else {
            format!("{:.1} µs", us)
        }
    }

    fn fmt_stats(samples: &[Duration]) -> String {
        let mut sorted = samples.to_vec();
        sorted.sort();
        let avg = samples.iter().sum::<Duration>() / samples.len() as u32;
        let p50 = sorted[sorted.len() / 2];
        let p95_idx = ((sorted.len() - 1) as f64 * 0.95).round() as usize;
        let p95 = sorted[p95_idx.min(sorted.len() - 1)];
        let max = *sorted.last().unwrap();
        format!(
            "avg {} | p50 {} | p95 {} | max {}",
            fmt_us(avg),
            fmt_us(p50),
            fmt_us(p95),
            fmt_us(max)
        )
    }

    #[test]
    fn cairo_detail_and_mini_render_offscreen() {
        let mut mon = Monitor::new();
        let dev = &mut mon.devices[0];
        let base_t = dev.stamp;
        for k in 0..10 {
            let st = base_t + k as f64 * 0.5;
            dev.stamp = st;
            for l in &mut dev.lines {
                l.push_back((st, (k * 10) as f64));
            }
        }
        let frame = draw::Frame {
            time: dev.stamp,
            smooth: true,
        };
        let surf = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, 320, 200).unwrap();
        let ctx = gtk::cairo::Context::new(&surf).unwrap();
        draw::detail(&ctx, 320., 200., dev, frame);

        let mini = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, 80, 58).unwrap();
        let mini_ctx = gtk::cairo::Context::new(&mini).unwrap();
        draw::mini(&mini_ctx, 80, 58, dev, frame);
    }

    #[test]
    #[ignore]
    fn run_all_benchmarks() {
        println!("\n================ MICRO-BENCHMARKS ================\n");

        let t0 = Instant::now();
        let mut mon = Monitor::new();
        println!(
            "Monitor::new()                     : {} ({} devices)",
            fmt_us(t0.elapsed()),
            mon.devices.len()
        );

        let t0 = Instant::now();
        let mut gpu = gpu::Sampler::default();
        gpu.sample();
        println!(
            "gpu::Sampler startup                : {} (present={})",
            fmt_us(t0.elapsed()),
            gpu.nvidia.is_some()
        );

        let t0 = Instant::now();
        let mut g = gpu.sample();
        let first_gpu = t0.elapsed();
        let mut gpu_times = Vec::new();
        for _ in 0..20 {
            let t = Instant::now();
            g = gpu.sample();
            gpu_times.push(t.elapsed());
        }
        let gpu_avg = gpu_times.iter().sum::<Duration>() / gpu_times.len() as u32;
        println!(
            "gpu::sample() first / avg(20)      : {} / {}",
            fmt_us(first_gpu),
            fmt_us(gpu_avg)
        );

        if let Some(ref nv) = gpu.nvidia {
            let mut p_times = Vec::new();
            let mut l_times = Vec::new();
            for _ in 0..20 {
                let t = Instant::now();
                let _ = nv.processes();
                p_times.push(t.elapsed());
                let t = Instant::now();
                let _ = nv.load_by_pid(0.5);
                l_times.push(t.elapsed());
            }
            println!(
                "nv.processes() avg(20)             : {}",
                fmt_us(p_times.iter().sum::<Duration>() / p_times.len() as u32)
            );
            println!(
                "nv.load_by_pid() avg(20)           : {}",
                fmt_us(l_times.iter().sum::<Duration>() / l_times.len() as u32)
            );
        }

        let t0 = Instant::now();
        mon.update(Some(&g), false);
        println!(
            "Monitor::update (net+diskT tick)   : {}",
            fmt_us(t0.elapsed())
        );

        let mut upd_times = Vec::new();
        for _ in 0..20 {
            let t = Instant::now();
            mon.update(Some(&g), false);
            upd_times.push(t.elapsed());
        }
        println!(
            "Monitor::update (normal, 20)       : {}",
            fmt_stats(&upd_times)
        );

        let mut tracker = lists::Tracker::default();
        let t0 = Instant::now();
        let rows1 = tracker.processes(gpu.nvidia.as_ref());
        println!(
            "Tracker::processes (cold, {} rows): {}",
            rows1.len(),
            fmt_us(t0.elapsed())
        );

        let mut proc_times = Vec::new();
        for _ in 0..8 {
            let t = Instant::now();
            let _ = tracker.processes(gpu.nvidia.as_ref());
            proc_times.push(t.elapsed());
        }
        println!(
            "Tracker::processes (warm, 8)       : {}",
            fmt_stats(&proc_times)
        );

        let mut cpu_dev = mon.devices[0].clone();
        let base_t = cpu_dev.stamp;
        for k in 0..120 {
            let st = base_t + k as f64 * 0.5;
            cpu_dev.stamp = st;
            for l in &mut cpu_dev.lines {
                if l.len() >= 120 {
                    l.pop_front();
                }
                l.push_back((st, ((k * 7) % 100) as f64));
            }
        }
        let surf = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, 850, 620).unwrap();
        let ctx = gtk::cairo::Context::new(&surf).unwrap();

        let f_smooth = draw::Frame {
            time: cpu_dev.stamp - 0.5,
            smooth: true,
        };
        let t0 = Instant::now();
        draw::detail(&ctx, 850., 620., &cpu_dev, f_smooth);
        println!(
            "draw::detail CPU smooth (cold)     : {}",
            fmt_us(t0.elapsed())
        );

        // Simulate new sample arriving (reusing surface!)
        let mut new_sample_times = Vec::new();
        for k in 1..=10 {
            let st = cpu_dev.stamp + 0.5;
            cpu_dev.stamp = st;
            for l in &mut cpu_dev.lines {
                l.pop_front();
                l.push_back((st, ((k * 13) % 100) as f64));
            }
            let f = draw::Frame {
                time: st - 0.5,
                smooth: true,
            };
            let t = Instant::now();
            draw::detail(&ctx, 850., 620., &cpu_dev, f);
            new_sample_times.push(t.elapsed());
        }
        println!(
            "draw::detail CPU smooth (new, 10)  : {}",
            fmt_us(new_sample_times.iter().sum::<Duration>() / new_sample_times.len() as u32)
        );

        let mut warm_times = Vec::new();
        for k in 1..=20 {
            let f = draw::Frame {
                time: cpu_dev.stamp - 0.5 + k as f64 * 0.02,
                smooth: true,
            };
            let t = Instant::now();
            draw::detail(&ctx, 850., 620., &cpu_dev, f);
            warm_times.push(t.elapsed());
        }
        println!(
            "draw::detail CPU smooth (warm,20)  : {}",
            fmt_us(warm_times.iter().sum::<Duration>() / warm_times.len() as u32)
        );

        let f_raw = draw::Frame {
            time: cpu_dev.stamp,
            smooth: false,
        };
        let mut raw_times = Vec::new();
        for _ in 0..20 {
            let t = Instant::now();
            draw::detail(&ctx, 850., 620., &cpu_dev, f_raw);
            raw_times.push(t.elapsed());
        }
        println!(
            "draw::detail CPU raw (avg 20)      : {}",
            fmt_us(raw_times.iter().sum::<Duration>() / raw_times.len() as u32)
        );

        let mini_surf =
            gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, 80, 58).unwrap();
        let mini_ctx = gtk::cairo::Context::new(&mini_surf).unwrap();
        let mut mini_times = Vec::new();
        for _ in 0..20 {
            let t = Instant::now();
            for d in &mon.devices {
                draw::mini(&mini_ctx, 80, 58, d, f_smooth);
            }
            mini_times.push(t.elapsed());
        }
        println!(
            "draw::mini x{} devices (avg 20)     : {}",
            mon.devices.len(),
            fmt_us(mini_times.iter().sum::<Duration>() / mini_times.len() as u32)
        );
        println!("\n==========================================================\n");
    }
}

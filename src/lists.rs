const ROW_HEIGHT: i32 = 42;
use crate::draw::{color, rounded, text};
use gtk::{gdk, gio};
use gtk::{
    prelude::*,
    DrawingArea,
    Orientation::{Horizontal, Vertical},
};
use std::collections::HashSet;
use std::{cell::RefCell, collections::HashMap, rc::Rc, time::Instant};
#[derive(Clone, Default)]
pub struct Row {
    pub name: String,
    pub cols: [String; 7],
    pub nums: [f64; 7],
    group: String,
    app_id: String,
    icon: String,
    key: String,
    start: u64,
    depth: usize,
    header: bool,
    open: bool,
    threads: u64,
}
#[derive(Default)]
pub struct Tracker {
    old: HashMap<(u32, u64), (u64, Option<u64>)>,
    apps: HashMap<String, Option<(String, String)>>,
    at: Option<Instant>,
    tcp: crate::tcp::Tcp,
    pss: HashMap<(u32, u64), (f64, u64)>,
    cgroups: HashMap<(u32, u64), Option<(String, u32, bool)>>,
    cycle: u32,
}
// Keep RSS from the last rollup so small changes accumulate. Shared pages
// can change PSS even at constant RSS, so also refresh every 64 cycles.
fn reusable_pss(cached: Option<(f64, u64)>, rss: u64, pid: u32, cycle: u32) -> Option<(f64, u64)> {
    cached.filter(|&(_, old)| {
        rss != 0
            && old != 0
            && pid % 64 != cycle % 64
            && (pid % 8 != cycle % 8 || rss.abs_diff(old) < 64)
    })
}

#[test]
fn pss_accumulates_and_expires() {
    let first = Some((1.0, 256));
    let next = reusable_pss(first, 296, 1, 9);
    assert_eq!(next, first);
    assert_eq!(reusable_pss(next, 330, 1, 17), None);
    assert_eq!(reusable_pss(first, 256, 1, 65), None);
    assert_eq!(reusable_pss(first, 0, 1, 2), None);
    assert_eq!(reusable_pss(Some((0., 0)), 10, 1, 2), None);
}

fn sys_constants() -> (f64, f64, f64) {
    static CONSTS: std::sync::OnceLock<(f64, f64, f64)> = std::sync::OnceLock::new();
    *CONSTS.get_or_init(|| {
        let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) } as f64;
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as f64;
        let cores = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1) as f64;
        (hz, page, cores)
    })
}
fn read_into(p: impl AsRef<std::path::Path>, buf: &mut String) -> bool {
    use std::io::Read;
    buf.clear();
    std::fs::File::open(p)
        .and_then(|mut f| f.read_to_string(buf))
        .is_ok()
}
fn parse(s: &str) -> Option<(String, u64, u64, u64, u64)> {
    let (name, rest) = s.rsplit_once(") ")?;
    let name = name.split_once('(')?.1;
    let parts: Vec<_> = rest.split_whitespace().collect();
    let v = |i: usize| parts.get(i)?.parse::<u64>().ok();
    Some((name.into(), v(11)? + v(12)?, v(19)?, v(21)?, v(17)?))
}
impl Tracker {
    pub fn processes(&mut self, gpu: Option<&crate::gpu::Nvidia>) -> Vec<Row> {
        if self.at.is_some_and(|t| t.elapsed().as_secs() > 3) {
            self.old.clear();
            self.tcp = Default::default();
            self.pss.clear();
            self.cgroups.clear();
        }
        let vram = gpu.map(|g| g.processes()).unwrap_or_default();
        let mut scopes = HashMap::new();
        let mut launchers = HashMap::new();
        let now = Instant::now();
        let dt = self
            .at
            .map(|t| now.duration_since(t).as_secs_f64())
            .unwrap_or(1.);
        let net = self.tcp.sample(dt);
        let load = gpu.and_then(|g| g.load_by_pid(dt));
        let mut pss = HashMap::with_capacity(self.pss.len());
        let mut cgroups = HashMap::with_capacity(self.cgroups.len());
        self.cycle = self.cycle.wrapping_add(1);
        let (hz, page, cores) = sys_constants();
        let mut new = HashMap::with_capacity(self.old.len());
        let mut rows = Vec::with_capacity(self.old.len().max(128));
        let mut buf = String::with_capacity(1024);
        for f in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
            let Ok(pid) = f.file_name().to_string_lossy().parse::<u32>() else {
                continue;
            };
            let path = f.path();
            if !read_into(path.join("stat"), &mut buf) {
                continue;
            }
            let Some((name, t, start, rss, threads)) = parse(&buf) else {
                continue;
            };
            let cpu = self
                .old
                .get(&(pid, start))
                .map(|last| 100. * t.saturating_sub(last.0) as f64 / (dt.max(0.01) * hz * cores));
            let cached = self.pss.get(&(pid, start)).copied().filter(|_| dt < 3.);
            let sample = if let Some(pair) = reusable_pss(cached, rss, pid, self.cycle) {
                pair
            } else if rss == 0 {
                (0., 0)
            } else {
                let fallback = rss as f64 * page / 1048576.;
                let value = if read_into(path.join("smaps_rollup"), &mut buf) {
                    buf.lines()
                        .find_map(|l| {
                            l.strip_prefix("Pss:")?
                                .split_whitespace()
                                .next()?
                                .parse::<f64>()
                                .ok()
                        })
                        .map(|kb| kb / 1024.)
                        .unwrap_or(fallback)
                } else {
                    fallback
                };
                (value, rss)
            };
            let mem = sample.0;
            pss.insert((pid, start), sample);
            let io = read_into(path.join("io"), &mut buf).then(|| {
                buf.lines()
                    .filter_map(|s| {
                        s.strip_prefix("read_bytes: ")
                            .or_else(|| s.strip_prefix("write_bytes: "))?
                            .parse::<u64>()
                            .ok()
                    })
                    .sum::<u64>()
            });
            let disk = io.and_then(|n| {
                Some(n.saturating_sub(self.old.get(&(pid, start))?.1?) as f64 / dt.max(0.01))
            });
            new.insert((pid, start), (t, io));
            let cg_scope = if let Some(cached_cg) = self
                .cgroups
                .remove(&(pid, start))
                .filter(|_| pid % 32 != self.cycle % 32)
            {
                cached_cg
            } else if read_into(path.join("cgroup"), &mut buf) {
                scope(&buf)
            } else {
                None
            };
            if let Some((ref id, leader, gnome)) = cg_scope {
                // The entire browser may share the scope of its first web app.
                if id == "com.google.Chrome"
                    || (gnome
                        && !launchers
                            .get(&leader)
                            .is_some_and(|v: &String| v == "com.google.Chrome"))
                    || !launchers.contains_key(&leader)
                {
                    launchers.insert(leader, id.clone());
                }
                scopes.insert(pid, leader);
            }
            cgroups.insert((pid, start), cg_scope);
            let mut row = Row {
                name,
                key: format!("pid:{pid}:{start}"),
                start,
                threads,
                nums: [
                    pid as f64,
                    cpu.unwrap_or(-1.),
                    mem,
                    disk.unwrap_or(-1.),
                    net.as_ref()
                        .map(|x| x.get(&pid).copied().unwrap_or(0.))
                        .unwrap_or(-1.),
                    load.as_ref()
                        .and_then(|x| {
                            x.get(&pid)
                                .copied()
                                .or_else(|| vram.contains_key(&pid).then_some(0.))
                        })
                        .unwrap_or(-1.),
                    vram.get(&pid).map(|x| *x as f64 / 1048576.).unwrap_or(-1.),
                ],
                ..Default::default()
            };
            row.format();
            rows.push(row)
        }
        for r in &mut rows {
            if r.nums[0] as u32 == std::process::id() {
                r.app_id = "mission-center-randy-lite".into();
                r.group = "Mission Center Randy Lite".into();
                r.icon = r.app_id.clone();
                continue;
            }
            let Some(leader) = scopes.get(&(r.nums[0] as u32)) else {
                continue;
            };
            let Some(id) = launchers.get(leader) else {
                continue;
            };
            let info = self.apps.entry(id.clone()).or_insert_with(|| desktop(id));
            if let Some((name, icon)) = info {
                r.app_id = id.clone();
                r.group = name.clone();
                r.icon = icon.clone();
            }
        }
        let mut seen = HashSet::new();
        for (&leader, id) in &launchers {
            if id != "com.google.Chrome" && !id.starts_with("chrome-") {
                continue;
            }
            for (id, name, icon) in crate::web_apps::active(leader) {
                if !seen.insert(id.clone()) {
                    continue;
                }
                let mut row = Row {
                    name: name.clone(),
                    group: name,
                    key: format!("web:{id}"),
                    app_id: id,
                    icon,
                    nums: [-1.; 7],
                    ..Default::default()
                };
                row.format();
                row.cols[0] = "Web".into();
                rows.push(row)
            }
        }
        self.pss = pss;
        self.cgroups = cgroups;
        self.at = Some(now);
        self.old = new;
        rows
    }
}
pub fn services() -> Vec<Row> {
    let mut rows = vec![];
    for user in [false, true] {
        let mut cmd = std::process::Command::new("/usr/bin/timeout");
        cmd.args(["-k", "1", "3", "/usr/bin/systemctl"]);
        if user {
            cmd.arg("--user");
        }
        let Ok(out) = cmd
            .args([
                "list-units",
                "--type=service",
                "--all",
                "--plain",
                "--no-pager",
                "--no-legend",
                "--full",
            ])
            .env("LC_ALL", "C")
            .output()
        else {
            continue;
        };
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let fields: Vec<_> = line.split_whitespace().collect();
            if fields.len() < 4 || !fields[0].ends_with(".service") {
                continue;
            }
            let state = match fields[2] {
                "active" => "Activo",
                "inactive" => "Inactivo",
                "failed" => "Fallido",
                "activating" => "Iniciando",
                s => s,
            };
            let sub = match fields[3] {
                "running" => "En ejecución",
                "exited" => "Finalizado",
                "dead" => "Detenido",
                "failed" => "Error",
                s => s,
            };
            rows.push(Row {
                key: format!("{user}:{}", fields[0]),
                name: fields[0].trim_end_matches(".service").into(),
                cols: [
                    if user { "Usuario" } else { "Sistema" }.into(),
                    state.into(),
                    sub.into(),
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                ],
                ..Default::default()
            });
        }
    }
    rows
}
fn scope(cg: &str) -> Option<(String, u32, bool)> {
    let name = cg
        .split('/')
        .find_map(|s| s.trim().strip_prefix("app-")?.strip_suffix(".scope"))?;
    let (id, pid) = name.rsplit_once('-')?;
    Some((
        id.trim_start_matches("gnome-").replace("\\x2d", "-"),
        pid.parse().ok()?,
        id.starts_with("gnome-"),
    ))
}
fn desktop(id: &str) -> Option<(String, String)> {
    let id = match id {
        "io.winspace.FileManager1" => "io.winspace.Development",
        "com.google.Chrome" => "google-chrome",
        s => s,
    };
    let app = if id == "org.gnome.Ptyxis" {
        gio::DesktopAppInfo::from_filename("/usr/share/applications/org.gnome.Ptyxis.desktop")?
    } else {
        gio::DesktopAppInfo::new(&format!("{id}.desktop"))?
    };
    if app.is_hidden() || app.is_nodisplay() {
        return None;
    }
    Some((
        app.display_name().to_string(),
        app.string("Icon").unwrap_or_default().to_string(),
    ))
}
fn load_icon(icon: &str) -> Option<gtk::gdk_pixbuf::Pixbuf> {
    if icon.is_empty() {
        return None;
    }
    let path = if icon.starts_with('/') {
        std::path::PathBuf::from(icon)
    } else {
        let theme = gtk::IconTheme::for_display(&gdk::Display::default()?);
        theme
            .lookup_icon(
                icon,
                &[],
                20,
                1,
                gtk::TextDirection::None,
                gtk::IconLookupFlags::empty(),
            )
            .file()?
            .path()?
    };
    gtk::gdk_pixbuf::Pixbuf::from_file_at_scale(path, 20, 20, true).ok()
}
impl Row {
    fn arrow_at(&self, x: f64) -> bool {
        let left = 12. + 18. * self.depth as f64;
        self.nums[0] == 0.
            && (self.header || self.key.starts_with("app:"))
            && (left - 7.0..left + 17.0).contains(&x)
    }

    fn format(&mut self) {
        for (k, &v) in self.nums.iter().enumerate() {
            self.cols[k] = if v < 0. {
                "—".into()
            } else {
                match k {
                    0 if v == 0. => String::new(),
                    0 => format!("{v:.0}"),
                    1 | 5 => format!("{v:.1}%"),
                    3 | 4 => crate::data::rate(v),
                    _ if v >= 1024. => format!("{:.2} GiB", v / 1024.),
                    _ => format!("{v:.1} MiB"),
                }
            };
        }
    }
    fn sum(name: String, key: String, rows: &[Row], header: bool, open: bool) -> Self {
        let mut r = Row {
            name,
            key,
            header,
            open,
            depth: usize::from(!header),
            ..Default::default()
        };
        if !header {
            r.app_id = rows[0].app_id.clone();
            r.icon = rows[0].icon.clone();
            r.group = r.name.clone()
        }
        for k in 1..7 {
            let mut values = rows
                .iter()
                .map(|r| r.nums[k])
                .filter(|v| *v >= 0.)
                .peekable();
            r.nums[k] = if values.peek().is_some() {
                values.sum()
            } else {
                -1.
            };
        }
        r.format();
        r
    }
}
struct Model {
    raw: Vec<Row>,
    shown: Vec<Row>,
    query: String,
    order: usize,
    reverse: bool,
    svc: bool,
    closed: HashSet<String>,
    expanded: HashSet<String>,
    heat: bool,
    selected: String,
    actions: Vec<gtk::glib::WeakRef<gtk::Button>>,
}
impl Model {
    fn sensitivity(&self) {
        let buttons: Vec<_> = self.actions.iter().filter_map(|b| b.upgrade()).collect();
        let Some(row) = self.shown.iter().find(|r| r.key == self.selected) else {
            for b in buttons {
                b.set_sensitive(false)
            }
            return;
        };
        if self.svc {
            for (i, b) in buttons.iter().enumerate() {
                b.set_sensitive(match i {
                    1 => row.cols[1] != "Activo",
                    3 => row.cols[1] == "Activo",
                    _ => true,
                })
            }
            return;
        }
        let [info, stop, kill] = buttons.as_slice() else {
            return;
        };
        let pid = row.nums[0] as u32;
        let app = row.key.starts_with("app:") && self.query.is_empty();
        let can_signal = |pid: u32| pid > 1 && pid != std::process::id() && owned(pid);
        let allowed = if app {
            self.raw
                .iter()
                .filter(|c| c.app_id == row.app_id)
                .all(|c| can_signal(c.nums[0] as u32))
        } else {
            can_signal(pid)
        };
        stop.set_sensitive(allowed);
        kill.set_sensitive(allowed);
        info.set_sensitive(pid > 0 || app);
        stop.set_tooltip_text(Some(if app {
            "Terminar aplicación"
        } else {
            "Terminar proceso"
        }));
        kill.set_tooltip_text(Some(if app {
            "Forzar cierre de la aplicación"
        } else {
            "Forzar cierre del proceso"
        }));
    }
    fn sort(&mut self) {
        let k = self.order;
        let reverse = self.reverse;
        let svc = self.svc;
        let compare = |a: &Row, b: &Row| {
            let ord = if k == 0 {
                a.name.cmp(&b.name)
            } else if svc {
                a.cols[k - 1].cmp(&b.cols[k - 1])
            } else {
                a.nums[k - 1].total_cmp(&b.nums[k - 1])
            };
            (if reverse { ord.reverse() } else { ord })
                .then(a.name.cmp(&b.name))
                .then(a.key.cmp(&b.key))
        };
        let q = &self.query;
        let mut filtered: Vec<_> = self
            .raw
            .iter()
            .filter(|r| {
                q.is_empty()
                    || r.name.to_lowercase().contains(q)
                    || r.group.to_lowercase().contains(q)
                    || r.cols[..if svc { 3 } else { 1 }]
                        .iter()
                        .any(|s| s.to_lowercase().contains(q))
            })
            .cloned()
            .collect();
        filtered.sort_by(compare);
        if svc {
            self.shown = filtered;
            self.sensitivity();
            return;
        }
        let (apps, mut other): (Vec<_>, Vec<_>) =
            filtered.into_iter().partition(|r| !r.group.is_empty());
        self.shown.clear();
        if !apps.is_empty() {
            let open = !self.closed.contains("apps");
            let pid_count = apps.iter().filter(|r| r.nums[0] > 0.).count();
            let mut header = Row::sum(String::new(), "apps".into(), &apps, true, open);
            let mut groups: HashMap<String, Vec<Row>> = HashMap::new();
            for r in apps {
                groups.entry(r.app_id.clone()).or_default().push(r)
            }
            header.name = format!("Aplicaciones ({}) · {} PID", groups.len(), pid_count);
            self.shown.push(header);
            if open {
                let mut parents = vec![];
                for (name, rows) in &groups {
                    if rows[0].nums[0] < 0. {
                        let mut web = rows[0].clone();
                        web.depth = 1;
                        parents.push(web);
                        continue;
                    }
                    let key = format!("app:{name}");
                    let open = self.expanded.contains(&key);
                    parents.push(Row::sum(rows[0].group.clone(), key, rows, false, open))
                }
                parents.sort_by(compare);
                for r in parents {
                    let children = r.open.then(|| groups.remove(&r.app_id).unwrap());
                    self.shown.push(r);
                    if let Some(mut rows) = children {
                        for c in &mut rows {
                            c.depth = 2
                        }
                        self.shown.extend(rows)
                    }
                }
            }
        }
        if !other.is_empty() {
            let open = !self.closed.contains("other");
            self.shown.push(Row::sum(
                format!("Procesos ({})", other.len()),
                "other".into(),
                &other,
                true,
                open,
            ));
            if open {
                for c in &mut other {
                    c.depth = 1
                }
                self.shown.extend(other)
            }
        }
        self.sensitivity();
    }
}
#[derive(Clone)]
pub struct Table {
    pub root: gtk::Box,
    pub entry: gtk::Entry,
    canvas: DrawingArea,
    model: Rc<RefCell<Model>>,
    count: gtk::Label,
    totals: Vec<gtk::Label>,
}
impl Table {
    pub fn context(&self) -> Option<gtk::Popover> {
        self.canvas
            .first_child()
            .and_downcast::<gtk::Popover>()
            .filter(|p| p.is_visible())
    }
    pub fn verify_total(&self) {
        let m = self.model.borrow();
        if m.svc {
            return;
        }
        let total = Row::sum("Total".into(), "total".into(), &m.raw, true, false);
        assert_eq!(self.totals.len(), 7);
        for (l, col) in self.totals.iter().zip(total.cols) {
            assert_eq!(l.text().as_str(), col);
        }
    }
    pub fn total(&self) -> usize {
        self.model.borrow().raw.len()
    }
    pub fn new(svc: bool, devices: Rc<RefCell<Vec<crate::Device>>>) -> Self {
        let root = gtk::Box::new(Vertical, 10);
        root.add_css_class("tabbody");
        let bar = gtk::Box::new(Horizontal, 8);
        let heading = gtk::Label::new(Some(if svc { "Servicios" } else { "Aplicaciones" }));
        heading.add_css_class("heading");
        bar.append(&heading);
        let count = gtk::Label::new(None);
        crate::cut(&count);
        count.set_xalign(0.);
        count.add_css_class("muted");
        bar.append(&count);
        let entry = gtk::Entry::builder()
            .placeholder_text(if svc {
                "Buscar servicio"
            } else {
                "Buscar nombre o PID"
            })
            .width_chars(16)
            .build();
        entry.set_max_width_chars(18);
        root.append(&bar);
        let headers = gtk::Box::new(Horizontal, 0);
        headers.add_css_class("headers");
        let width = if svc { 146 } else { 101 };
        let table = gtk::Box::new(Vertical, 0);
        root.append(&table);
        table.set_vexpand(true);
        table.append(&headers);
        let mut totals = vec![];
        if !svc {
            let line = gtk::Box::new(Horizontal, 0);
            line.add_css_class("total-row");
            line.set_height_request(ROW_HEIGHT);
            line.set_tooltip_text(Some(
                "Suma de todos los procesos medidos, sin duplicar los grupos ni las ventanas web",
            ));
            let name = crate::label("Total", "total-name");
            name.set_margin_start(13);
            name.set_hexpand(true);
            line.append(&name);
            for _ in 0..7 {
                let label = gtk::Label::new(None);
                label.set_width_request(width);
                label.set_ellipsize(gtk::pango::EllipsizeMode::End);
                label.set_max_width_chars(1);
                line.append(&label);
                totals.push(label);
            }
            table.append(&line);
        }
        let scroll = gtk::ScrolledWindow::builder()
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        let canvas = DrawingArea::new();
        canvas.set_hexpand(true);
        scroll.set_child(Some(&canvas));
        table.append(&scroll);
        let note = gtk::Label::new(Some(if svc {
            "Servicios de systemd  ·  Sistema y sesión de usuario"
        } else {
            "CPU sobre el total del equipo  ·  Memoria proporcional (RSS si no hay acceso)  ·  TCP y disco en ambos sentidos"
        }));
        crate::cut(&note);
        note.set_xalign(0.);
        note.add_css_class("muted");
        root.append(&note);
        let model = Rc::new(RefCell::new(Model {
            raw: vec![],
            shown: vec![],
            query: String::new(),
            order: if svc { 0 } else { 3 },
            reverse: !svc,
            closed: HashSet::new(),
            expanded: HashSet::new(),
            heat: true,
            selected: String::new(),
            actions: vec![],
            svc,
        }));
        let this = Self {
            totals,
            root,
            entry,
            canvas: canvas.clone(),
            model: model.clone(),
            count,
        };
        if !svc {
            toolbar(&bar, &model, &canvas, &this.count)
        } else {
            service_ui::toolbar(&bar, &model, &canvas)
        }
        context::install(&canvas, &model);
        bar.append(&this.entry);
        let headings: &[&str] = if svc {
            &["Nombre", "Ámbito", "Estado", "Detalle"]
        } else {
            &[
                "Nombre", "PID", "CPU", "Memoria", "Disco", "Red TCP", "GPU", "VRAM",
            ]
        };

        let buttons: Vec<_> = headings
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let b = gtk::Button::with_label(s);
                if i == 0 {
                    b.set_hexpand(true);
                    b.child()
                        .unwrap()
                        .downcast::<gtk::Label>()
                        .unwrap()
                        .set_xalign(0.)
                } else {
                    b.set_width_request(width)
                }
                headers.append(&b);
                b
            })
            .collect();
        let init = model.borrow().order;
        buttons[init].set_label(&format!(
            "{} {}",
            headings[init],
            if svc { "↑" } else { "↓" }
        ));
        for (i, b) in buttons.iter().enumerate() {
            let btns: Vec<_> = buttons.iter().map(|b| b.downgrade()).collect();
            let model = model.clone();
            let canvas = canvas.clone();
            let scroll = scroll.downgrade();
            b.connect_clicked(move |_| {
                let mut m = model.borrow_mut();
                m.reverse = if m.order == i {
                    !m.reverse
                } else {
                    !svc && i > 0
                };
                m.order = i;
                m.sort();
                for (j, x) in btns.iter().enumerate() {
                    if let Some(x) = x.upgrade() {
                        x.set_label(&format!(
                            "{}{}",
                            headings[j],
                            if j != i {
                                ""
                            } else if m.reverse {
                                " ↓"
                            } else {
                                " ↑"
                            }
                        ))
                    }
                }
                if let Some(s) = scroll.upgrade() {
                    s.vadjustment().set_value(0.)
                }
                canvas.queue_draw()
            });
        }
        let model2 = model.clone();
        let cv = canvas.clone();
        let count = this.count.clone();
        let scroll = scroll.downgrade();
        this.entry.connect_changed(move |e| {
            let mut m = model2.borrow_mut();
            m.selected.clear();
            m.query = e.text().trim().to_lowercase();
            m.closed.clear();
            if !m.query.is_empty() {
                m.expanded = m
                    .raw
                    .iter()
                    .filter(|r| !r.group.is_empty())
                    .map(|r| format!("app:{}", r.app_id))
                    .collect();
            } else {
                m.expanded.clear();
            }
            m.sort();
            refresh(&cv, &count, &m);
            if let Some(s) = scroll.upgrade() {
                s.vadjustment().set_value(0.)
            }
        });
        let mut_icons = RefCell::new(HashMap::new());
        canvas.set_draw_func(move |_, c, w, _| {
            let devices = devices.borrow();
            let palette = [
                0,
                crate::data::BLUE,
                crate::data::MEM,
                crate::data::DISK,
                crate::data::NET,
                crate::data::GREEN,
                crate::data::GREEN,
            ]
            .map(|base| {
                let mut group = devices.iter().filter(|d| d.color == base);
                let Some(first) = group.next() else {
                    return base;
                };
                if group.all(|d| d.ink == first.ink) {
                    first.ink
                } else {
                    base
                }
            });
            let m = model.borrow();
            let w = w as f64;
            if m.shown.is_empty() {
                text(
                    c,
                    if m.raw.is_empty() {
                        "Esperando datos…"
                    } else {
                        "Sin coincidencias"
                    },
                    12.,
                    28.,
                    14.,
                    0xbebebe,
                    false,
                    false,
                );
                return;
            }
            let (_, y1, _, y2) = c.clip_extents().unwrap_or((0., 0., w, 1000.));
            for i in (y1 / ROW_HEIGHT as f64) as usize
                ..m.shown.len().min((y2 / ROW_HEIGHT as f64) as usize + 1)
            {
                let row = &m.shown[i];
                let top = i as f64 * ROW_HEIGHT as f64;
                let y = top + 4.;
                let selected = row.key == m.selected;
                if selected || row.header || i % 2 == 0 {
                    if selected {
                        color(c, 0x448bf0, 0.30)
                    } else if row.header {
                        color(c, 0x659fea, 0.14)
                    } else {
                        color(c, 0xffffff, 0.024)
                    }
                    c.rectangle(0., top, w, ROW_HEIGHT as f64);
                    let _ = c.fill();
                }
                let n = if svc { 3 } else { 7 };
                let _ = c.save();
                c.rectangle(0., top, w - width as f64 * n as f64 - 3., ROW_HEIGHT as f64);
                c.clip();
                let mut left = 12.;
                if !svc {
                    left += row.depth as f64 * 18.;
                    if row.start == 0 && row.nums[0] == 0. {
                        color(c, 0xe2e5ea, 1.);
                        if row.open {
                            c.move_to(left, y + 15.);
                            c.line_to(left + 9., y + 15.);
                            c.line_to(left + 4.5, y + 20.);
                        } else {
                            c.move_to(left + 2., y + 12.);
                            c.line_to(left + 7., y + 17.);
                            c.line_to(left + 2., y + 22.);
                        }
                        c.close_path();
                        let _ = c.fill();
                    }
                    left += 17.;
                    if !row.header {
                        let mut cache = mut_icons.borrow_mut();
                        if let Some(pix) = cache
                            .entry(row.icon.clone())
                            .or_insert_with(|| load_icon(&row.icon))
                        {
                            c.set_source_pixbuf(pix, left, y + 7.);
                            let _ = c.paint();
                        } else {
                            let _ = c.save();
                            c.translate(left + 2., y + 9.);
                            crate::draw::icon(
                                c,
                                if row.group.is_empty() {
                                    "services"
                                } else {
                                    "apps"
                                },
                                16,
                                0x99afc3,
                            );
                            let _ = c.restore();
                        }
                        left += 28.;
                    }
                }
                text(
                    c,
                    &row.name,
                    left,
                    y + 22.,
                    15.,
                    0xe8e8e8,
                    row.header,
                    false,
                );
                let _ = c.restore();
                for k in 0..n {
                    let x = w - (n - k) as f64 * width as f64;
                    let mut ink = if svc { 0xc5c5c9 } else { 0xffffff };
                    if !svc && m.heat && k > 0 && !row.header {
                        let val = row.nums[k] / [1., 20., 1024., 10485760., 1048576., 30., 512.][k];
                        if val > 0.01 {
                            color(c, palette[k], 0.075 + val.min(1.) * 0.32);
                            rounded(
                                c,
                                x + 2.,
                                top + 2.,
                                width as f64 - 4.,
                                ROW_HEIGHT as f64 - 4.,
                                4.,
                            );
                            let _ = c.fill();
                        }
                    }
                    if svc && k == 1 {
                        ink = match row.cols[1].as_str() {
                            "Activo" => 0x52d39c,
                            "Fallido" => 0xff7968,
                            _ => 0x92929a,
                        }
                    }
                    c.set_font_size(15.);
                    text(
                        c,
                        &row.cols[k],
                        x + width as f64 / 2.
                            - c.text_extents(&row.cols[k])
                                .map(|e| e.x_advance() / 2.)
                                .unwrap_or(0.),
                        y + 22.,
                        15.,
                        ink,
                        row.header,
                        false,
                    );
                }
            }
        });
        this
    }
    pub fn fill(&self, rows: Vec<Row>) {
        let mut m = self.model.borrow_mut();
        if !m.svc {
            let total = Row::sum("Total".into(), "total".into(), &rows, true, false);
            for (label, val) in self.totals.iter().zip(total.cols) {
                label.set_text(&val);
            }
        }
        m.raw = rows;
        m.sort();
        refresh(&self.canvas, &self.count, &m);
    }
}
fn refresh(cv: &DrawingArea, count: &gtk::Label, m: &Model) {
    if m.svc {
        count.set_text(&format!("{} de {}", m.shown.len(), m.raw.len()))
    } else {
        count.set_text(&format!(
            "{} programas · {} procesos",
            m.raw
                .iter()
                .filter(|r| !r.group.is_empty())
                .map(|r| &r.app_id)
                .collect::<HashSet<_>>()
                .len(),
            m.raw.iter().filter(|r| r.nums[0] > 0.).count()
        ))
    }
    cv.set_content_height((m.shown.len().max(2) * ROW_HEIGHT as usize) as i32);
    cv.queue_draw();
}
#[test]
fn stat_names() {
    let s = "12 (a) b) S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21";
    assert_eq!(parse(s), Some(("a) b".into(), 23, 19, 21, 17)));
}

#[path = "context.rs"]
mod context;
#[path = "service_ui.rs"]
mod service_ui;
fn toolbar(bar: &gtk::Box, model: &Rc<RefCell<Model>>, cv: &DrawingArea, count: &gtk::Label) {
    let icon = |name: &str, tip: &str| {
        let b = gtk::Button::from_icon_name(name);
        b.set_tooltip_text(Some(tip));
        bar.append(&b);
        b
    };
    let heat = icon("view-grid-symbolic", "Activar o desactivar mapa de calor");
    heat.add_css_class("active-tool");
    let expand = icon(
        "pan-down-symbolic",
        "Expandir o contraer todos los programas",
    );
    let info = icon("dialog-information-symbolic", "Detalles del proceso");
    let stop = icon("media-playback-stop-symbolic", "Terminar proceso");
    let kill = icon("window-close-symbolic", "Forzar cierre del proceso");
    for b in [&info, &stop, &kill] {
        b.set_sensitive(false)
    }
    let m = model.clone();
    let c = cv.clone();
    heat.connect_clicked(move |b| {
        let mut m = m.borrow_mut();
        m.heat = !m.heat;
        if m.heat {
            b.add_css_class("active-tool")
        } else {
            b.remove_css_class("active-tool")
        }
        c.queue_draw()
    });
    let m = model.clone();
    let c = cv.clone();
    let ct = count.clone();
    expand.connect_clicked(move |b| {
        let mut m = m.borrow_mut();
        m.closed.clear();
        if m.expanded.is_empty() {
            m.expanded = m
                .raw
                .iter()
                .filter(|r| !r.group.is_empty())
                .map(|r| format!("app:{}", r.app_id))
                .collect();
            b.set_icon_name("pan-up-symbolic");
        } else {
            m.expanded.clear();
            b.set_icon_name("pan-down-symbolic");
        }
        m.sort();
        refresh(&c, &ct, &m)
    });
    for (b, sig) in [(&info, 0), (&stop, libc::SIGTERM), (&kill, libc::SIGKILL)] {
        let m = model.clone();
        b.connect_clicked(move |b| {
            let Some(parent) = b.root().and_downcast::<gtk::Window>() else {
                return;
            };
            let m = m.borrow();
            if let Some(r) = m.shown.iter().find(|r| r.key == m.selected) {
                if r.nums[0] > 0. {
                    dialog(&parent, r.clone(), sig, vec![r.clone()])
                } else if r.key.starts_with("app:") && m.query.is_empty() {
                    let members: Vec<_> = m
                        .raw
                        .iter()
                        .filter(|c| c.app_id == r.app_id && c.nums[0] > 0.)
                        .cloned()
                        .collect();
                    if !members.is_empty() {
                        dialog(&parent, r.clone(), sig, members)
                    }
                }
            }
        });
    }
    model.borrow_mut().actions = vec![info.downgrade(), stop.downgrade(), kill.downgrade()];
    let gesture = gtk::GestureClick::new();
    gesture.set_button(1);
    let m = model.clone();
    let c = cv.downgrade();
    let ct = count.clone();
    gesture.connect_pressed(move |_, n, x, y| {
        let Some(c) = c.upgrade() else { return };
        let mut m = m.borrow_mut();
        let Some(row) = m.shown.get((y / ROW_HEIGHT as f64) as usize).cloned() else {
            return;
        };
        let pid = row.nums[0] as u32;
        m.selected = row.key.clone();
        m.sensitivity();
        if row.nums[0] < 0. {
            c.queue_draw();
            return;
        }
        if row.arrow_at(x) && n == 1 {
            if row.header {
                if !m.closed.remove(&row.key) {
                    m.closed.insert(row.key);
                }
            } else if !m.expanded.remove(&row.key) {
                m.expanded.insert(row.key);
            }
            m.sort();
        } else if pid > 0 && n == 2 {
            if let Some(parent) = c.root().and_downcast::<gtk::Window>() {
                dialog(&parent, row.clone(), 0, vec![row])
            }
        }
        refresh(&c, &ct, &m)
    });
    cv.add_controller(gesture);
}
fn owned(pid: u32) -> bool {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(format!("/proc/{pid}")).is_ok_and(|s| s.uid() == unsafe { libc::geteuid() })
}
fn signal(r: &Row, sig: i32) -> Result<(), String> {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    let pid = r.nums[0] as u32;
    if pid <= 1 || pid == std::process::id() || !owned(pid) {
        return Err("Proceso protegido o de otro usuario".into());
    }
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let handle = unsafe { OwnedFd::from_raw_fd(fd as i32) };
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
    if !parse(&stat).is_some_and(|(name, _, start, _, _)| name == r.name && start == r.start) {
        return Err("El proceso ya cambió o terminó".into());
    }
    if unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            handle.as_raw_fd(),
            sig,
            std::ptr::null::<libc::siginfo_t>(),
            0,
        )
    } != 0
    {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok(())
}
fn dialog(parent: &gtk::Window, r: Row, sig: i32, members: Vec<Row>) {
    let pid = &r.cols[0];
    let group = r.nums[0] == 0.;
    let title = if group {
        format!("{} · {} procesos", r.name, members.len())
    } else {
        format!("{}  ·  PID {pid}", r.name)
    };
    let action = match sig {
        libc::SIGTERM => "Terminar",
        libc::SIGKILL => "Forzar cierre",
        libc::SIGSTOP => "Suspender",
        libc::SIGCONT => "Reanudar",
        libc::SIGHUP => "Enviar SIGHUP",
        libc::SIGINT => "Enviar SIGINT",
        _ => "Cerrar",
    };
    let detail = if sig == 0 {
        let path = if group {
            r.app_id.clone()
        } else {
            std::fs::read_link(format!("/proc/{pid}/exe"))
                .map(|p| p.display().to_string())
                .unwrap_or("—".into())
        };
        format!(
            "{}\n\nCPU   {}     ·     Memoria   {}\nDisco   {}     ·     TCP   {}\nGPU   {}     ·     VRAM   {}\nHilos   {}",
            path, r.cols[1], r.cols[2], r.cols[3], r.cols[4],r.cols[5],r.cols[6], members.iter().map(|m|m.threads).sum::<u64>()
        )
    } else if matches!(sig, libc::SIGCONT | libc::SIGSTOP) {
        let target = if group {
            "todos los procesos de esta aplicación"
        } else {
            "este proceso"
        };
        format!("¿{action} {target}?")
    } else {
        if group {
            format!("¿{action} todos los procesos de esta aplicación? Puedes perder cambios sin guardar.")
        } else {
            format!("¿{action} este proceso? Puedes perder cambios sin guardar.")
        }
    };
    let d = gtk::MessageDialog::builder()
        .transient_for(parent)
        .modal(true)
        .text(title)
        .secondary_text(detail)
        .build();
    d.add_button(
        if sig == 0 { "Cerrar" } else { "Cancelar" },
        gtk::ResponseType::Cancel,
    );
    if sig != 0 {
        d.add_button(action, gtk::ResponseType::Accept)
            .add_css_class("danger");
    }
    d.set_default_response(gtk::ResponseType::Cancel);
    d.connect_response(move |d, id| {
        if id == gtk::ResponseType::Accept && sig != 0 {
            let mut errors = vec![];
            for m in &members {
                if let Err(e) = signal(m, sig) {
                    if std::path::Path::new(&format!("/proc/{}", m.cols[0])).exists() {
                        errors.push(e);
                    }
                }
            }
            if let Some(err) = errors.first() {
                d.set_secondary_text(Some(&err));
                d.set_response_sensitive(gtk::ResponseType::Accept, false);
                return;
            }
        }
        d.close();
    });
    d.present()
}

#[test]
fn scope_and_desktop() {
    assert_eq!(
        scope(r"0::/user.slice/app-gnome-mission\x2dcenter-420.scope"),
        Some(("mission-center".into(), 420, true))
    );
    assert_eq!(scope("0::/system.slice/dbus.service"), None);
}
#[test]
fn groups_and_search() {
    let mut m = Model {
        raw: vec![],
        shown: vec![],
        query: String::new(),
        order: 3,
        reverse: true,
        svc: false,
        closed: HashSet::new(),
        expanded: HashSet::new(),
        heat: true,
        selected: String::new(),
        actions: vec![],
    };
    for i in 1..=3 {
        let mut r = Row {
            app_id: "Browser".into(),
            group: if i < 3 {
                "Browser".into()
            } else {
                String::new()
            },
            nums: [i as f64, 2., 30., -1., -1., -1., -1.],
            ..Default::default()
        };
        r.format();
        m.raw.push(r);
    }
    m.sort();
    assert_eq!(m.shown.len(), 4);
    assert!(m.shown[1].arrow_at(34.));
    assert!(!m.shown[1].arrow_at(57.));
    assert!(!m.shown[1].arrow_at(210.));
    assert!(m.shown[0].arrow_at(15.));
    assert!(!m.shown[0].arrow_at(38.));
    assert_eq!(m.shown[1].nums, [0., 4., 60., -1., -1., -1., -1.]);
    m.expanded.insert("app:Browser".into());
    m.sort();
    assert_eq!(m.shown.len(), 6);
    m.query = "2".into();
    m.sort();
    assert_eq!(m.shown.len(), 3);
    assert_eq!(m.shown[2].cols[0], "2");
}
#[test]
fn own_test_child_only() {
    for sig in [libc::SIGTERM, libc::SIGKILL] {
        let mut child = std::process::Command::new("/usr/bin/sleep")
            .arg("5")
            .spawn()
            .unwrap();
        let pid = child.id();
        let (name, _, start, _, _) =
            parse(&std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap()).unwrap();
        let mut r = Row {
            name,
            start: start + 1,
            ..Default::default()
        };
        r.nums[0] = pid as f64;
        assert!(signal(&r, sig).is_err());
        assert!(child.try_wait().unwrap().is_none());
        r.start = start;
        signal(&r, sig).unwrap();
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(child.wait().unwrap().signal(), Some(sig));
    }
}

#[test]
fn total_counts_each_pid_once() {
    let rows = vec![
        Row {
            nums: [2., 10., 5., 400., 30., 2., -1.],
            ..Default::default()
        },
        Row {
            nums: [3., 4., 8., 20., 10., 0., -1.],
            ..Default::default()
        },
        Row {
            nums: [-1.; 7],
            ..Default::default()
        },
    ];
    let total = Row::sum("Total".into(), "total".into(), &rows, true, false);
    assert_eq!(total.nums, [0., 14., 13., 420., 40., 2., -1.]);
    assert_eq!(total.cols[0], "");
    assert_eq!(total.cols[6], "—");
}

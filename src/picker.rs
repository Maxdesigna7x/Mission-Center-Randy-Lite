use super::*;
use gtk::cairo::LinearGradient;
use std::collections::BTreeMap;

pub type Palette = BTreeMap<String, u32>;
pub fn load() -> Palette {
    let file = preferences().with_file_name("colors.json");
    let mut colors: Palette = std::fs::read(file)
        .ok()
        .and_then(|s| serde_json::from_slice(&s).ok())
        .unwrap_or_default();
    colors.retain(|_, v| *v <= 0xffffff);
    colors
}
fn save(id: &str, ink: u32, default: u32) -> std::io::Result<()> {
    let file = preferences().with_file_name("colors.json");
    let mut map = load();
    if ink == default {
        map.remove(id);
    } else {
        map.insert(id.into(), ink);
    }
    std::fs::create_dir_all(file.parent().unwrap())?;
    let tmp = file.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&tmp, serde_json::to_vec_pretty(&map)?)?;
    std::fs::rename(tmp, file)
}
fn previous(default: u32) -> u32 {
    match default {
        data::MEM => 0xFE8324,
        data::DISK => 0x16CABD,
        data::NET => 0x783DD9,
        data::GREEN => 0x20BF6B,
        _ => default,
    }
}
fn parse(s: &str) -> Option<u32> {
    let s = s.trim();
    let s = s.strip_prefix('#').unwrap_or(s);
    if s.len() != 6 || !s.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(s, 16).ok()
}
#[derive(Clone, Copy)]
struct Hsv {
    h: f64,
    s: f64,
    v: f64,
}
impl Hsv {
    fn from(ink: u32) -> Self {
        let [r, g, b] = [ink >> 16, (ink >> 8) & 255, ink & 255].map(|x| x as f64 / 255.);
        let v = r.max(g).max(b);
        let delta = v - r.min(g).min(b);
        let h = if delta == 0. {
            0.
        } else if v == r {
            ((g - b) / delta).rem_euclid(6.)
        } else if v == g {
            2. + (b - r) / delta
        } else {
            4. + (r - g) / delta
        };
        Self {
            h: h / 6.,
            s: if v == 0. { 0. } else { delta / v },
            v,
        }
    }
    fn rgb(self) -> u32 {
        let channel = |n: f64| {
            let x = (self.h * 6. + n).rem_euclid(6.);
            (255. * self.v * (1. - self.s * x.min(4. - x).clamp(0., 1.))).round() as u32
        };
        (channel(5.) << 16) | (channel(3.) << 8) | channel(1.)
    }
}
#[test]
fn colors() {
    for ink in [
        0,
        0xffffff,
        0xff0000,
        0x00ff00,
        0x0000ff,
        0x222222,
        data::BLUE,
        data::MEM,
        data::DISK,
        data::NET,
        data::GREEN,
    ] {
        for color in [ink, previous(ink)] {
            assert_eq!(Hsv::from(color).rgb(), color);
            assert_eq!(parse(&format!("#{color:06X}")), Some(color))
        }
    }
    assert_eq!(parse("ff9800"), Some(0xff9800));
    for s in ["#123", "-00001", "12345z", "FF883300"] {
        assert!(parse(s).is_none())
    }
}
fn chip(ink: Rc<Cell<u32>>, size: i32) -> DrawingArea {
    let a = DrawingArea::builder()
        .content_width(size)
        .content_height(size)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .build();
    a.set_draw_func(move |_, c, w, h| {
        draw::rounded(c, 1., 1., w as f64 - 2., h as f64 - 2., 5.);
        draw::color(c, ink.get(), 1.);
        let _ = c.fill_preserve();
        c.set_line_width(1.);
        c.set_source_rgba(1., 1., 1., 0.32);
        let _ = c.stroke();
    });
    a
}
pub fn button(d: &Device) -> gtk::MenuButton {
    let b = gtk::MenuButton::new();
    b.set_valign(gtk::Align::Center);
    b.add_css_class("swatch");
    b.set_visible(false);
    b.set_cursor_from_name(Some("pointer"));
    set_chip(&b, d);
    b
}
fn set_chip(b: &gtk::MenuButton, d: &Device) {
    b.set_property("child", chip(Rc::new(Cell::new(d.ink)), 23));
    b.set_tooltip_text(Some(&format!("Color de {} · #{:06X}", d.title, d.ink)));
}
fn cursor(c: &gtk::cairo::Context, x: f64, y: f64) {
    for (width, color) in [(4., 0x222222), (2., 0xffffff)] {
        c.arc(x, y, 7., 0., std::f64::consts::TAU);
        draw::color(c, color, 1.);
        c.set_line_width(width);
        let _ = c.stroke();
    }
}
fn field(state: Rc<Cell<Hsv>>, hue: bool) -> DrawingArea {
    let a = DrawingArea::builder()
        .content_width(260)
        .content_height(if hue { 28 } else { 178 })
        .build();
    a.set_cursor_from_name(Some("crosshair"));
    a.set_draw_func(move |_, c, w, h| {
        let (w, h) = (w as f64, h as f64);
        let hsv = state.get();
        if hue {
            let g = LinearGradient::new(9., 0., w - 9., 0.);
            for (i, [r, gc, b]) in [
                [1., 0., 0.],
                [1., 1., 0.],
                [0., 1., 0.],
                [0., 1., 1.],
                [0., 0., 1.],
                [1., 0., 1.],
                [1., 0., 0.],
            ]
            .into_iter()
            .enumerate()
            {
                g.add_color_stop_rgb(i as f64 / 6., r, gc, b);
            }
            draw::rounded(c, 3., h / 2. - 6., w - 6., 12., 6.);
            let _ = c.set_source(&g);
            let _ = c.fill();
            cursor(c, 9. + hsv.h * (w - 18.), h / 2.)
        } else {
            draw::rounded(c, 1., 1., w - 2., h - 2., 9.);
            draw::color(
                c,
                Hsv {
                    h: hsv.h,
                    s: 1.,
                    v: 1.,
                }
                .rgb(),
                1.,
            );
            let _ = c.fill_preserve();
            let white = LinearGradient::new(1., 0., w - 1., 0.);
            white.add_color_stop_rgb(0., 1., 1., 1.);
            white.add_color_stop_rgba(1., 1., 1., 1., 0.);
            let _ = c.set_source(&white);
            let _ = c.fill_preserve();
            let dark = LinearGradient::new(0., 1., 0., h - 1.);
            dark.add_color_stop_rgba(0., 0., 0., 0., 0.);
            dark.add_color_stop_rgb(1., 0., 0., 0.);
            let _ = c.set_source(&dark);
            let _ = c.fill();
            cursor(
                c,
                (1. + hsv.s * (w - 2.)).clamp(9., w - 9.),
                (1. + (1. - hsv.v) * (h - 2.)).clamp(9., h - 9.),
            )
        }
    });
    a
}
pub fn open(panel: &Rc<Panel>, i: usize, b: &gtk::MenuButton) {
    let (ink, default, id) = {
        let devs = panel.devices.borrow();
        let d = &devs[i];
        (d.ink, d.color, d.id.clone())
    };
    let pop = gtk::Popover::new();
    pop.set_position(gtk::PositionType::Right);
    let body = Flex::new(Vertical, 7);
    body.add_css_class("color-picker");
    let state = Rc::new(Cell::new(Hsv::from(ink)));
    let preview = Rc::new(Cell::new(ink));
    let square = field(state.clone(), false);
    let hue = field(state.clone(), true);
    body.append(&square);
    body.append(&hue);
    let controls = Flex::new(Horizontal, 7);
    let sample = chip(preview.clone(), 36);
    controls.append(&sample);
    let entry = gtk::Entry::builder()
        .width_chars(8)
        .hexpand(true)
        .text(format!("#{ink:06X}"))
        .build();
    entry.set_tooltip_text(Some("Color hexadecimal · #RRGGBB"));
    controls.append(&entry);
    body.append(&controls);
    let updating = Rc::new(Cell::new(false));
    let update = {
        let p = Rc::downgrade(panel);
        let sq = square.downgrade();
        let bar = hue.downgrade();
        let e = entry.downgrade();
        let preview = preview.clone();
        let state = state.clone();
        let updating = updating.clone();
        Rc::new(move |hsv: Hsv, write: bool| {
            let color = hsv.rgb();
            preview.set(color);
            state.set(hsv);
            sample.queue_draw();
            if let Some(a) = sq.upgrade() {
                a.queue_draw()
            }
            if let Some(a) = bar.upgrade() {
                a.queue_draw()
            }
            if let Some(e) = e.upgrade() {
                e.remove_css_class("invalid");
                if write {
                    updating.set(true);
                    e.set_text(&format!("#{color:06X}"));
                    updating.set(false)
                }
            }
            if let Some(p) = p.upgrade() {
                p.devices.borrow_mut()[i].ink = color;
                p.rows[i].area.queue_draw();
                if p.active.get() == i {
                    p.render()
                }
            }
        })
    };
    for (area, is_hue) in [(&square, false), (&hue, true)] {
        let gesture = gtk::GestureDrag::new();
        gesture.set_button(1);
        let state = state.clone();
        let update = update.clone();
        let a = area.downgrade();
        let change = Rc::new(move |x: f64, y: f64| {
            let Some(a) = a.upgrade() else { return };
            let (w, h) = (a.width() as f64, a.height() as f64);
            let mut v = state.get();
            if is_hue {
                v.h = ((x - 9.) / (w - 18.)).clamp(0., 1.)
            } else {
                v.s = ((x - 1.) / (w - 2.)).clamp(0., 1.);
                v.v = 1. - ((y - 1.) / (h - 2.)).clamp(0., 1.)
            }
            update(v, true)
        });
        let start = change.clone();
        gesture.connect_drag_begin(move |_, x, y| start(x, y));
        gesture.connect_drag_update(move |g, x, y| {
            if let Some((sx, sy)) = g.start_point() {
                change(sx + x, sy + y)
            }
        });
        area.add_controller(gesture);
    }
    for (rgb, tip) in [
        (default, "Predeterminado"),
        (previous(default), "Paleta anterior"),
    ] {
        if rgb == default && tip == "Paleta anterior" {
            continue;
        }
        let preset = Button::new();
        preset.set_child(Some(&chip(Rc::new(Cell::new(rgb)), 22)));
        preset.set_tooltip_text(Some(&format!("{tip} · #{rgb:06X}")));
        let update = update.clone();
        preset.connect_clicked(move |_| update(Hsv::from(rgb), true));
        controls.append(&preset)
    }
    entry.connect_changed(move |e| {
        if updating.get() {
            return;
        }
        if let Some(color) = parse(e.text().as_str()) {
            update(Hsv::from(color), false)
        } else {
            e.add_css_class("invalid")
        }
    });
    let weak = pop.downgrade();
    entry.connect_activate(move |e| {
        if parse(e.text().as_str()).is_some() {
            if let Some(p) = weak.upgrade() {
                p.popdown()
            }
        }
    });
    let p = Rc::downgrade(panel);
    let button = b.downgrade();
    let saved = Cell::new(ink);
    pop.connect_closed(move |_| {
        let color = preview.get();
        if color != saved.get() {
            if let Err(err) = save(&id, color, default) {
                eprintln!("Color: {err}")
            } else {
                saved.set(color)
            }
        }
        if let (Some(p), Some(button)) = (p.upgrade(), button.upgrade()) {
            set_chip(&button, &p.devices.borrow()[i]);
        }
    });
    pop.set_child(Some(&body));
    b.set_popover(Some(&pop));
}

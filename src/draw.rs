use crate::data::*;
use gtk::cairo::{Context as C, FontSlant, FontWeight};
pub fn color(c: &C, v: u32, a: f64) {
    let [r, g, b] = rgb(v);
    c.set_source_rgba(r, g, b, a)
}
fn rgb(v: u32) -> [f64; 3] {
    [v >> 16, (v >> 8) & 255, v & 255].map(|x| x as f64 / 255.)
}
pub fn rounded(c: &C, x: f64, y: f64, w: f64, h: f64, r: f64) {
    c.new_sub_path();
    for (i, (a, b)) in [
        (x + w - r, y + r),
        (x + w - r, y + h - r),
        (x + r, y + h - r),
        (x + r, y + r),
    ]
    .into_iter()
    .enumerate()
    {
        let angle = (i as f64 - 1.) * std::f64::consts::FRAC_PI_2;
        c.arc(a, b, r, angle, angle + std::f64::consts::FRAC_PI_2)
    }
    c.close_path();
}
pub fn text(c: &C, s: &str, x: f64, y: f64, size: f64, ink: u32, bold: bool, right: bool) {
    c.select_font_face(
        "Adwaita Sans",
        FontSlant::Normal,
        if bold {
            FontWeight::Bold
        } else {
            FontWeight::Normal
        },
    );
    c.set_font_size(size);
    color(c, ink, 1.);
    let len = if right {
        c.text_extents(s).map(|e| e.x_advance()).unwrap_or(0.)
    } else {
        0.
    };
    c.move_to(x - len, y);
    let _ = c.show_text(s);
}
fn stroke(c: &C, points: &[(f64, f64)]) {
    for (i, (x, y)) in points.iter().enumerate() {
        if i == 0 {
            c.move_to(*x, *y)
        } else {
            c.line_to(*x, *y)
        }
    }
    let _ = c.stroke();
}
pub fn icon(c: &C, name: &str, w: i32, ink: u32) {
    let _ = c.save();
    c.scale(w as f64 / 24., w as f64 / 24.);
    color(c, ink, 1.);
    c.set_line_width(1.8);
    c.set_line_join(gtk::cairo::LineJoin::Round);
    c.set_line_cap(gtk::cairo::LineCap::Round);
    match name {
        "options" => {
            for y in [4., 12., 20.] {
                c.arc(12., y, 2.1, 0., std::f64::consts::TAU);
                let _ = c.fill();
            }
        }
        "pencil" => {
            c.set_line_width(5.);
            c.set_line_cap(gtk::cairo::LineCap::Butt);
            stroke(c, &[(5., 19.), (17., 7.)]);
            stroke(c, &[(18., 6.), (20., 4.)]);
            c.move_to(2., 22.);
            c.line_to(3.3, 17.);
            c.line_to(7., 20.7);
            let _ = c.fill();
        }
        "check" => {
            c.set_line_width(3.);
            stroke(c, &[(3., 12.), (9., 18.), (21., 5.)])
        }
        "grip" => {
            for x in [9., 15.] {
                for y in [5., 12., 19.] {
                    c.arc(x, y, 2., 0., std::f64::consts::TAU);
                    let _ = c.fill();
                }
            }
        }
        "pulse" => stroke(
            c,
            &[
                (1., 13.),
                (6., 13.),
                (9., 4.),
                (14., 20.),
                (17., 10.),
                (20., 13.),
                (23., 13.),
            ],
        ),
        "apps" => {
            for x in [3., 14.] {
                for y in [3., 14.] {
                    rounded(c, x, y, 7., 7., 1.5);
                    let _ = c.stroke();
                }
            }
        }
        "services" => {
            for (y, x) in [(5., 8.), (12., 16.), (19., 10.)] {
                stroke(c, &[(2., y), (x - 2., y)]);
                stroke(c, &[(x + 2., y), (22., y)]);
                c.arc(x, y, 2., 0., 6.284);
                let _ = c.stroke();
            }
        }
        "pause" => {
            c.set_line_width(3.);
            for x in [8., 16.] {
                stroke(c, &[(x, 5.), (x, 19.)])
            }
        }
        "play" => {
            c.move_to(6., 3.);
            c.line_to(20., 12.);
            c.line_to(6., 21.);
            c.close_path();
            let _ = c.fill();
        }
        "min" => stroke(c, &[(5., 13.), (19., 13.)]),
        "max" => {
            rounded(c, 5., 5., 14., 14., 1.5);
            let _ = c.stroke();
        }
        "close" => {
            stroke(c, &[(5., 5.), (19., 19.)]);
            stroke(c, &[(5., 19.), (19., 5.)]);
        }
        _ => {}
    }
    let _ = c.restore();
}
#[derive(Clone, Copy)]
pub struct Frame {
    pub time: f64,
    pub smooth: bool,
}
impl Frame {
    fn x(self, stamp: f64, w: f64) -> f64 {
        w * (1. + (stamp - self.time) / 60.)
    }
}
#[test]
fn timeline() {
    let f = Frame {
        time: 100.,
        smooth: true,
    };
    assert_eq!(f.x(40., 600.), 0.);
    assert_eq!(f.x(100., 600.), 600.);
    assert_eq!(f.x(99.5, 600.), 595.);
}
type Traces = std::collections::HashMap<
    (usize, i32, i32),
    (
        (u64, u32, u64, usize, u64, u64),
        gtk::cairo::ImageSurface,
        f64,
    ),
>;
thread_local! {static TRACES:std::cell::RefCell<Traces>=std::cell::RefCell::new(Traces::new());}
fn trace(c: &C, line: &Line, ink: u32, w: f64, h: f64, top: f64, mini: bool, frame: Frame) -> f64 {
    let x0 = frame.x(line[0].0, w);
    let y = |v: f64| h - 1.5 - (h - 3.) * (v / top.max(0.001)).clamp(0., 1.);
    let smooth_curve = frame.smooth && !mini && w >= 280.;
    let mut prev = (x0, y(line[0].1));
    let mut min_y = prev.1;
    c.move_to(prev.0, prev.1);
    for &(stamp, v) in line.iter().skip(1) {
        let point = (frame.x(stamp, w), y(v));
        min_y = min_y.min(point.1);
        if smooth_curve {
            let dx = (point.0 - prev.0) * 0.36;
            c.curve_to(prev.0 + dx, prev.1, point.0 - dx, point.1, point.0, point.1);
        } else {
            c.line_to(point.0, point.1)
        }
        prev = point;
    }
    if prev.0 < w {
        c.line_to(w, prev.1)
    }
    let saved = c.copy_path().ok();
    c.line_to(w.max(frame.x(line.back().unwrap().0, w)), h);

    c.line_to(x0, h);
    c.close_path();
    color(c, ink, 100. / 255.);
    let _ = c.fill();
    if let Some(p) = saved {
        c.append_path(&p);
        color(c, ink, 1.);
        c.set_line_join(gtk::cairo::LineJoin::Round);
        c.set_line_width(if mini { 1.25 } else { 1.8 });
        let _ = c.stroke();
    }
    // Bézier controls stay between endpoint heights. Allow for the stroke,
    // antialiasing and bilinear sampling at the edge of the cached trace.
    (min_y - 3.).floor().max(0.)
}
fn graph(
    c: &C,
    line: &Line,
    ink: u32,
    plot: usize,
    w: f64,
    h: f64,
    top: f64,
    mini: bool,
    frame: Frame,
) {
    if w < 5. || h < 5. {
        return;
    }
    let _ = c.save();
    let r = if mini { 5. } else { 8. };
    rounded(c, 0.5, 0.5, w - 1., h - 1., r);
    c.clip();
    if !mini {
        c.set_line_width(1.);
        color(c, 0x8d8d96, 0.12);
        let nx = (w / 52.).round().max(3.) as usize;
        let ny = (h / 33.).round().max(2.) as usize;
        for i in 1..nx {
            let x = (i as f64 * w / nx as f64).floor() + 0.5;
            c.move_to(x, 0.);
            c.line_to(x, h);
        }
        for i in 1..ny {
            let y = (i as f64 * h / ny as f64).floor() + 0.5;
            c.move_to(0., y);
            c.line_to(w, y);
        }
        let _ = c.stroke();
    }
    if !line.is_empty() {
        if !mini && frame.smooth {
            let newest = line.back().unwrap().0;
            let pad = (w * 0.1).ceil() + 3.;
            let offset = frame.x(newest, w) - w;
            let key = (plot, w as i32, h as i32);
            let signature = (
                newest.to_bits(),
                ink,
                top.to_bits(),
                line.len(),
                line.back().unwrap().1.to_bits(),
                line.front().unwrap().1.to_bits(),
            );
            let drawn = TRACES.with(|cache| {
                let mut cache = cache.borrow_mut();
                // A different tab or window size changes the cache keys.
                cache.retain(|k, _| k.0 != plot || *k == key);
                let needs_redraw = cache.get(&key).is_none_or(|entry| entry.0 != signature);
                if needs_redraw {
                    let surface = if let Some((_, existing, _)) = cache.get(&key) {
                        existing.clone()
                    } else {
                        let Ok(s) = gtk::cairo::ImageSurface::create(
                            gtk::cairo::Format::ARgb32,
                            (w + pad + 2.) as i32,
                            h as i32,
                        ) else {
                            return false;
                        };
                        s
                    };
                    let Ok(ctx) = C::new(&surface) else {
                        return false;
                    };
                    ctx.set_operator(gtk::cairo::Operator::Clear);
                    let _ = ctx.paint();
                    ctx.set_operator(gtk::cairo::Operator::Over);
                    ctx.translate(pad, 0.);
                    let min_y = trace(
                        &ctx,
                        line,
                        ink,
                        w,
                        h,
                        top,
                        false,
                        Frame {
                            time: newest,
                            smooth: true,
                        },
                    );
                    cache.insert(key, (signature, surface, min_y));
                }
                let (_, surface, min_y) = &cache[&key];
                if c.set_source_surface(surface, offset - pad, 0.).is_err() {
                    return false;
                }
                c.source().set_filter(gtk::cairo::Filter::Bilinear);
                c.rectangle(0., *min_y, w, h - min_y);
                let _ = c.fill();
                true
            });
            if !drawn {
                trace(c, line, ink, w, h, top, mini, frame);
            }
        } else {
            trace(c, line, ink, w, h, top, mini, frame);
        }
    }
    let _ = c.restore();
    rounded(c, 0.5, 0.5, w - 1., h - 1., r);
    color(c, ink, if mini { 0.52 } else { 0.29 });
    c.set_line_width(1.);
    let _ = c.stroke();
}
fn maximum(d: &Device, n: usize) -> f64 {
    if d.id == "gpu" && n == 1 {
        if let Some(total) = d.vram_total_mib {
            return total as f64 / 1024.;
        }
    }
    if (n == 0 && d.color != NET) || d.id == "cpu" || d.graphs[n] == "Temperatura" {
        100.
    } else {
        d.lines[n].iter().map(|p| p.1).fold(1., f64::max) * 1.1
    }
}
pub fn mini(c: &C, w: i32, h: i32, d: &Device, frame: Frame) {
    graph(
        c,
        &d.lines[0],
        d.ink,
        0,
        w as f64,
        h as f64,
        maximum(d, 0),
        true,
        frame,
    )
}
thread_local! {static LAST_DEVICE:std::cell::RefCell<String>=const{std::cell::RefCell::new(String::new())};}
pub fn detail(c: &C, w: f64, h: f64, d: &Device, frame: Frame) {
    LAST_DEVICE.with(|last| {
        let mut last = last.borrow_mut();
        if *last != d.id {
            TRACES.with(|cache| cache.borrow_mut().clear());
            last.clone_from(&d.id);
        }
    });
    let ink = d.ink;
    let cpu = d.id == "cpu";
    let top = maximum(d, 0);
    let label = if d.color == NET {
        rate(top)
    } else {
        "100%".into()
    };
    let gh = if cpu {
        (h * 0.205).round()
    } else {
        (h * 0.47).round()
    };
    let _ = c.save();
    if cpu {
        c.translate(0., h - gh - 45.)
    }
    text(c, d.graphs[0], 0., 15., 15., 0xc9c9cc, true, false);
    text(c, &label, w, 14., 13., 0xffffff, false, true);
    c.translate(0., 25.);
    graph(c, &d.lines[0], ink, 0, w, gh, top, false, frame);
    c.translate(0., -25.);
    text(c, "60 segundos", 0., gh + 43., 13., 0x99999e, false, false);
    text(c, "Ahora", w, gh + 43., 13., 0x99999e, false, true);
    let _ = c.restore();
    let n = d.lines.len() - 1;
    if n == 0 {
        return;
    }
    let mut y = if cpu { 0. } else { gh + 65. };
    if cpu {
        text(
            c,
            "Procesadores lógicos",
            0.,
            y + 15.,
            15.,
            0xc9c9cc,
            true,
            false,
        );
        y += 27.;
    }
    let cols = if cpu {
        if n <= 4 {
            n
        } else if n <= 12 {
            4
        } else {
            (n as f64 * 2.).sqrt().ceil() as usize
        }
    } else {
        2
    };
    let rows = n.div_ceil(cols);
    let gap = 10.;
    let cw = ((w + gap) / cols as f64 - gap).floor();
    let end = if cpu { h - gh - 65. } else { h };
    let ch = ((end - y + gap) / rows as f64 - gap).floor();
    for j in 0..n {
        let i = j + 1;
        let x = j % cols;
        let row = j / cols;
        let _ = c.save();
        c.translate(x as f64 * (cw + gap), y + row as f64 * (ch + gap));
        let val = d.last(i);
        let s = if cpu {
            pct(val)
        } else if d.graphs[i] == "Temperatura" {
            val.map(|v| format!("{v:.0} °C")).unwrap_or("—".into())
        } else if d.graphs[i] == "Frecuencia GPU" {
            val.map(|v| format!("{v:.2} GHz")).unwrap_or("—".into())
        } else if d.id == "gpu" && i == 1 {
            match (val, d.vram_total_mib) {
                (Some(used), Some(total)) if cw >= 265. => {
                    format!("{used:.1} / {:.1} GiB", total as f64 / 1024.)
                }
                (_, Some(total)) => format!("{:.1} GiB", total as f64 / 1024.),
                _ => "—".into(),
            }
        } else if d.id == "mem" {
            val.map(|v| format!("{v:.1} GiB")).unwrap_or("—".into())
        } else {
            val.map(rate).unwrap_or("—".into())
        };
        let title = if cpu {
            format!("CPU {j}")
        } else {
            d.graphs[i].to_owned()
        };
        if ch >= 48. {
            text(c, &title, 1., 14., 14., 0xbebec3, false, false);
            text(c, &s, cw - 1., 14., 14., 0xffffff, true, true);
            c.translate(0., 23.);
            graph(
                c,
                &d.lines[i],
                ink,
                i,
                cw,
                ch - 23.,
                maximum(d, i),
                false,
                frame,
            );
        } else {
            graph(c, &d.lines[i], ink, i, cw, ch, maximum(d, i), false, frame);
        }
        let _ = c.restore();
    }
}

#[test]
fn vram_scale_tracks_capacity_not_recent_usage() {
    let mut gpu = Device::default();
    gpu.id = "gpu".into();
    gpu.graphs = vec!["Uso de GPU", "Memoria de vídeo", "Temperatura"];
    gpu.lines = vec![Line::new(); 3];
    gpu.vram_total_mib = Some(12288);
    for used in [1., 11., 0.5] {
        gpu.lines[1].push_back((0., used));
        assert_eq!(maximum(&gpu, 1), 12.);
    }
    gpu.vram_total_mib = Some(8192);
    assert_eq!(maximum(&gpu, 1), 8.);
    assert_eq!(maximum(&gpu, 0), 100.);
    assert_eq!(maximum(&gpu, 2), 100.);
}

#[test]
fn compare_cached_clipping() {
    use gtk::cairo::{Format, ImageSurface};
    for width in [185, 850] {
        for amp in [0., 1., 20., 55., 100.] {
            TRACES.with(|t| t.borrow_mut().clear());
            let line: Line = (0..120)
                .map(|i| (i as f64 * 0.5, ((i * 37) % 100) as f64 * amp / 100.))
                .collect();
            let paint = || {
                let mut canvas = ImageSurface::create(Format::ARgb32, width, 150).unwrap();
                {
                    let ctx = C::new(&canvas).unwrap();
                    graph(
                        &ctx,
                        &line,
                        0x338AE8,
                        0,
                        width as f64,
                        150.,
                        100.,
                        false,
                        Frame {
                            time: 59.23,
                            smooth: true,
                        },
                    );
                }
                let bytes = canvas.data().unwrap().to_vec();
                bytes
            };
            let clipped = paint();
            TRACES.with(|cache| cache.borrow_mut().values_mut().next().unwrap().2 = 0.);
            let full = paint();
            assert!(clipped == full, "width {width}, amp {amp}");
        }
    }
}

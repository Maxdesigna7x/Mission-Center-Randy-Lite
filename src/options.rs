use super::*;
const SPEEDS: [(u64, &str); 5] = [
    (250, "0,25 s"),
    (500, "0,5 s"),
    (1000, "1 s"),
    (2000, "2 s"),
    (5000, "5 s"),
];
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Settings {
    pub ms: u64,
    pub smooth: bool,
}
impl Settings {
    pub fn label(self) -> &'static str {
        SPEEDS.iter().find(|x| x.0 == self.ms).unwrap().1
    }
    pub fn seconds(self) -> f64 {
        self.ms as f64 / 1000.
    }
    fn parse(s: &str) -> Self {
        let mut parts = s.split_whitespace();
        let ms = parts
            .next()
            .and_then(|x| x.parse().ok())
            .filter(|n| SPEEDS.iter().any(|p| p.0 == *n))
            .unwrap_or(500);
        let smooth = parts.next() != Some("false");
        Self { ms, smooth }
    }
    pub fn load() -> Self {
        Self::parse(
            &std::fs::read_to_string(preferences().with_file_name("refresh")).unwrap_or_default(),
        )
    }
    pub fn save(self) {
        let path = preferences().with_file_name("refresh");
        if let Err(e) = std::fs::create_dir_all(path.parent().unwrap())
            .and_then(|_| std::fs::write(path, format!("{} {}\n", self.ms, self.smooth)))
        {
            eprintln!("Opciones: {e}")
        }
    }
}
#[test]
fn defaults() {
    assert_eq!(
        Settings::parse(""),
        Settings {
            ms: 500,
            smooth: true
        }
    );
    assert_eq!(
        Settings::parse("2000 false"),
        Settings {
            ms: 2000,
            smooth: false
        }
    );
    assert_eq!(Settings::parse("0 true").ms, 500);
}
pub(super) fn menu(ui: &Rc<UI>, b: &gtk::MenuButton) {
    let pop = gtk::Popover::new();
    let box_ = Flex::new(Vertical, 3);
    box_.add_css_class("options");
    let title = label("Intervalo de actualización", "option-head");
    box_.append(&title);
    let mut first = None;
    for (ms, text) in SPEEDS {
        let check = gtk::CheckButton::with_label(text);
        if let Some(group) = first.as_ref() {
            check.set_group(Some(group))
        } else {
            first = Some(check.clone())
        }
        check.set_active(ms == ui.panel.settings.get().ms);
        let u = Rc::downgrade(ui);
        check.connect_toggled(move |c| {
            if c.is_active() {
                if let Some(u) = u.upgrade() {
                    u.apply(Settings {
                        ms,
                        ..u.panel.settings.get()
                    })
                }
            }
        });
        box_.append(&check)
    }
    box_.append(&gtk::Separator::new(Horizontal));
    let line = Flex::new(Horizontal, 18);
    let l = label("Suavizar gráficas", "option-head");
    l.set_hexpand(true);
    line.append(&l);
    let toggle = gtk::Switch::new();
    toggle.set_valign(gtk::Align::Center);
    toggle.set_active(ui.panel.settings.get().smooth);
    let u = Rc::downgrade(ui);
    toggle.connect_active_notify(move |s| {
        if let Some(u) = u.upgrade() {
            u.apply(Settings {
                smooth: s.is_active(),
                ..u.panel.settings.get()
            })
        }
    });
    line.append(&toggle);
    box_.append(&line);
    pop.set_child(Some(&box_));
    b.set_popover(Some(&pop))
}

use super::*;
use gtk::{Box as Flex, Button, Popover, Window};

fn item(list: &Flex, label: &str, icon: &str, enabled: bool, activate: impl Fn() + 'static) {
    let button = Button::new();
    button.set_vexpand(true);
    let line = Flex::new(Horizontal, 10);
    line.append(&gtk::Image::from_icon_name(icon));
    let text = gtk::Label::new(Some(label));
    text.set_xalign(0.);
    text.set_hexpand(true);
    line.append(&text);
    button.set_sensitive(enabled);
    button.set_child(Some(&line));
    button.connect_clicked(move |_| activate());
    list.append(&button);
}
fn separator(list: &Flex) {
    list.append(&gtk::Separator::new(Horizontal))
}
fn action(
    list: &Flex,
    pop: &Popover,
    label: &str,
    icon: &str,
    enabled: bool,
    activate: impl Fn(&Window) + 'static,
) {
    let weak = pop.downgrade();
    item(list, label, icon, enabled, move || {
        let Some(pop) = weak.upgrade() else { return };
        let Some(w) = pop.root().and_downcast::<Window>() else {
            return;
        };
        pop.popdown();
        activate(&w);
    });
}
fn services(list: &Flex, pop: &Popover, row: &Row) {
    for (title, icon, op, enabled) in [
        (
            "Iniciar",
            "media-playback-start-symbolic",
            "start",
            row.cols[1] != "Activo",
        ),
        ("Reiniciar", "view-refresh-symbolic", "restart", true),
        (
            "Detener",
            "media-playback-stop-symbolic",
            "stop",
            row.cols[1] == "Activo",
        ),
        ("Propiedades", "dialog-information-symbolic", "show", true),
    ] {
        if op == "show" {
            separator(list)
        }
        let row = row.clone();
        action(list, pop, title, icon, enabled, move |w| {
            service_ui::request(w.clone(), row.clone(), title, op)
        })
    }
}
fn processes(pages: &gtk::Stack, list: &Flex, pop: &Popover, row: &Row, m: &Model) {
    if row.nums[0] < 0. {
        let name = row.name.clone();
        action(
            list,
            pop,
            "Propiedades",
            "dialog-information-symbolic",
            true,
            move |w| {
                let d=gtk::MessageDialog::builder().modal(true).transient_for(w).text(&name)
                .secondary_text("Aplicación web de Chrome. Comparte procesos con el navegador. Puedes cerrarla desde su ventana.")
                .buttons(gtk::ButtonsType::Close).build();
                d.connect_response(|d, _| d.close());
                d.present();
            },
        );
        return;
    }
    let group = row.nums[0] == 0.;
    // Capture identities at the click, before the next refresh reorders the list.
    let members = Rc::new(if group {
        m.raw
            .iter()
            .filter(|r| r.app_id == row.app_id && r.nums[0] > 0.)
            .cloned()
            .collect::<Vec<_>>()
    } else {
        vec![row.clone()]
    });
    let allowed = (!group || m.query.is_empty())
        && !members.is_empty()
        && members.iter().all(|r| {
            let pid = r.nums[0] as u32;
            pid > 1 && pid != std::process::id() && owned(pid)
        });
    let add = |list: &Flex, label: &str, icon: &str, sig: i32| {
        let row = row.clone();
        let members = members.clone();
        action(list, pop, label, icon, sig == 0 || allowed, move |w| {
            dialog(w, row.clone(), sig, (*members).clone())
        })
    };
    add(
        list,
        if group {
            "Terminar aplicación"
        } else {
            "Terminar proceso"
        },
        "media-playback-stop-symbolic",
        libc::SIGTERM,
    );
    add(
        list,
        "Forzar cierre",
        "window-close-symbolic",
        libc::SIGKILL,
    );
    let signals = Flex::new(Vertical, 1);
    pages.add_named(&signals, Some("signals"));
    let sub = pages.downgrade();
    item(
        list,
        "Enviar señal",
        "pan-end-symbolic",
        allowed,
        move || {
            if let Some(pages) = sub.upgrade() {
                pages.set_visible_child_name("signals")
            }
        },
    );
    let back = pages.downgrade();
    item(&signals, "Volver", "pan-start-symbolic", true, move || {
        if let Some(pages) = back.upgrade() {
            pages.set_visible_child_name("main")
        }
    });
    separator(&signals);
    for (label, icon, sig) in [
        (
            "Suspender · STOP",
            "media-playback-pause-symbolic",
            libc::SIGSTOP,
        ),
        (
            "Reanudar · CONT",
            "media-playback-start-symbolic",
            libc::SIGCONT,
        ),
        ("Interrumpir · INT", "process-stop-symbolic", libc::SIGINT),
        ("SIGHUP", "view-refresh-symbolic", libc::SIGHUP),
    ] {
        add(&signals, label, icon, sig)
    }
    separator(list);
    add(list, "Propiedades", "dialog-information-symbolic", 0);
}
pub(super) fn install(canvas: &DrawingArea, model: &Rc<RefCell<Model>>) {
    canvas.connect_unmap(|c| {
        if let Some(pop) = c.first_child().and_downcast::<Popover>() {
            pop.popdown();
            if pop.parent().is_some() {
                pop.unparent()
            }
        }
    });
    let click = gtk::GestureClick::new();
    click.set_button(3);
    let model = model.clone();
    click.connect_pressed(move |g, _, x, y| {
        let Some(canvas) = g.widget() else { return };
        let mut m = model.borrow_mut();
        let Some(row) = m.shown.get((y / ROW_HEIGHT as f64) as usize).cloned() else {
            return;
        };
        if row.header {
            return;
        }
        m.selected = row.key.clone();
        m.sensitivity();
        canvas.queue_draw();
        let pop = Popover::builder()
            .has_arrow(false)
            .position(gtk::PositionType::Bottom)
            .build();
        pop.add_css_class("row-menu");
        let list = Flex::new(Vertical, 1);
        let pages = gtk::Stack::new();
        pages.add_named(&list, Some("main"));
        if m.svc {
            services(&list, &pop, &row)
        } else {
            processes(&pages, &list, &pop, &row, &m)
        }
        pop.set_child(Some(&pages));
        pop.set_parent(&canvas);
        pop.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        pop.connect_closed(|p| {
            if p.parent().is_some() {
                p.unparent()
            }
        });
        pop.popup()
    });
    canvas.add_controller(click)
}

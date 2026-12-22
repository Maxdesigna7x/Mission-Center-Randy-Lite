use super::*;
use gtk::{glib, Button, MessageDialog, ResponseType, Window};

fn execute(row: &Row, operation: &str) -> Result<String, String> {
    if !matches!(operation, "start" | "stop" | "restart" | "show") {
        return Err("Operación no válida".into());
    }
    if row.name.is_empty() || row.name.contains(['*', '?', '[', '/']) {
        return Err("Nombre de servicio no válido".into());
    }
    let mut cmd = std::process::Command::new("/usr/bin/timeout");
    cmd.args(["-k", "1", "40", "/usr/bin/systemctl", "--no-pager"]);
    match row.cols[0].as_str() {
        "Usuario" => {
            cmd.arg("--user");
        }
        "Sistema" => {
            cmd.arg("--system");
        }
        _ => return Err("Ámbito no válido".into()),
    }
    if operation == "show" {
        cmd.arg("--property=Description,ActiveState,SubState,MainPID,MemoryCurrent,UnitFileState,FragmentPath");
    }
    let out = cmd
        .args([operation, "--", &format!("{}.service", row.name)])
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        let msg = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        return Err(if msg.is_empty() {
            "No se pudo confirmar el cambio de estado".into()
        } else {
            msg
        });
    }
    let mut lines = vec![];
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        let title = match key {
            "Description" => "Descripción",
            "ActiveState" => "Estado",
            "SubState" => "Detalle",
            "MainPID" => "PID principal",
            "UnitFileState" => "Inicio",
            "FragmentPath" => "Archivo",
            "MemoryCurrent" => {
                if let Ok(bytes) = val.parse::<u64>() {
                    lines.push(format!("Memoria   {:.1} MiB", bytes as f64 / 1048576.))
                }
                continue;
            }
            _ => continue,
        };
        lines.push(format!("{title}   {val}"));
    }
    Ok(lines.join("\n"))
}
fn run(parent: &Window, row: Row, op: &'static str) {
    let d = MessageDialog::builder()
        .transient_for(parent)
        .modal(true)
        .text(format!("{} · {}", row.name, row.cols[0]))
        .secondary_text("Consultando systemd…")
        .build();
    d.add_button("Cerrar", ResponseType::Close);
    d.connect_response(|d, _| d.close());
    d.present();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(execute(&row, op));
    });
    glib::timeout_add_local(std::time::Duration::from_millis(80), move || {
        if !d.is_visible() {
            return glib::ControlFlow::Break;
        }
        match rx.try_recv() {
            Ok(Ok(_)) if op != "show" => d.close(),
            Ok(Ok(text)) | Ok(Err(text)) => d.set_secondary_text(Some(&text)),
            Err(std::sync::mpsc::TryRecvError::Empty) => return glib::ControlFlow::Continue,
            Err(_) => d.set_secondary_text(Some("No se obtuvo respuesta")),
        }
        glib::ControlFlow::Break
    });
}
pub(super) fn toolbar(bar: &gtk::Box, model: &Rc<RefCell<Model>>, canvas: &DrawingArea) {
    let mut buttons = vec![];
    for (icon, tip, op) in [
        ("dialog-information-symbolic", "Detalles", "show"),
        ("media-playback-start-symbolic", "Iniciar", "start"),
        ("view-refresh-symbolic", "Reiniciar", "restart"),
        ("media-playback-stop-symbolic", "Detener", "stop"),
    ] {
        let b = Button::from_icon_name(icon);
        b.set_sensitive(false);
        b.set_tooltip_text(Some(tip));
        bar.append(&b);
        let m = model.clone();
        b.connect_clicked(move |b| {
            let Some(parent) = b.root().and_downcast::<Window>() else {
                return;
            };
            let m = m.borrow();
            let Some(row) = m.shown.iter().find(|r| r.key == m.selected).cloned() else {
                return;
            };
            request(parent, row, tip, op)
        });
        buttons.push(b)
    }
    model.borrow_mut().actions = buttons.iter().map(|b| b.downgrade()).collect();
    let click = gtk::GestureClick::new();
    click.set_button(1);
    let m = model.clone();
    let c = canvas.downgrade();
    click.connect_pressed(move |_, n, _, y| {
        let Some(c) = c.upgrade() else { return };
        let mut m = m.borrow_mut();
        let Some(row) = m.shown.get((y / ROW_HEIGHT as f64) as usize).cloned() else {
            return;
        };
        m.selected = row.key.clone();
        m.sensitivity();
        c.queue_draw();
        if n == 2 {
            if let Some(w) = c.root().and_downcast::<Window>() {
                run(&w, row, "show")
            }
        }
    });
    canvas.add_controller(click)
}
#[test]
fn guard() {
    let mut r = Row::default();
    r.cols[0] = "Usuario".into();
    r.name = "*".into();
    assert!(execute(&r, "stop").is_err());
    assert!(execute(&r, "enable").is_err());
}

#[test]
#[ignore = "Requiere una sesión systemd de usuario y crea una unidad transitoria propia"]
fn transient_unit() {
    let name = format!(
        "lite-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let mut r = Row {
        name,
        ..Default::default()
    };
    r.cols[0] = "Usuario".into();
    assert!(std::process::Command::new("/usr/bin/systemd-run")
        .args([
            "--user",
            "--collect",
            "--unit",
            &r.name,
            "/usr/bin/sleep",
            "20"
        ])
        .status()
        .unwrap()
        .success());
    let result = (|| -> Result<(), String> {
        execute(&r, "start")?;
        let first = execute(&r, "show")?;
        execute(&r, "restart")?;
        let second = execute(&r, "show")?;
        let pid = |s: &str| {
            s.lines()
                .find_map(|l| l.strip_prefix("PID principal   ")?.parse::<u32>().ok())
        };
        if pid(&first).unwrap_or(0) == 0
            || pid(&second).unwrap_or(0) == 0
            || pid(&first) == pid(&second)
        {
            return Err("No se reinició".into());
        }
        Ok(())
    })();
    execute(&r, "stop").unwrap();
    result.unwrap();
}

pub(super) fn request(parent: Window, row: Row, tip: &'static str, op: &'static str) {
    if op == "show" {
        run(&parent, row, op);
        return;
    }
    let d = MessageDialog::builder()
        .transient_for(&parent)
        .modal(true)
        .text(format!("¿{tip} {}.service?", row.name))
        .secondary_text(format!(
            "Ámbito de {}. El cambio puede afectar a otros programas.",
            row.cols[0].to_lowercase()
        ))
        .build();
    d.add_button("Cancelar", ResponseType::Cancel);
    d.add_button(tip, ResponseType::Accept);
    d.set_default_response(ResponseType::Cancel);
    d.connect_response(move |d, id| {
        d.close();
        if id == ResponseType::Accept {
            run(&parent, row.clone(), op)
        }
    });
    d.present()
}

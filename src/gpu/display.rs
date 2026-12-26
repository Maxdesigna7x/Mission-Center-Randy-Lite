use super::{command, files, number};
use std::{
    fs,
    path::{Path, PathBuf},
};
use wayland_client::{delegate_noop, protocol::wl_registry, Connection, Dispatch, QueueHandle};
use wayland_protocols::wp::linux_dmabuf::zv1::client::{
    zwp_linux_dmabuf_feedback_v1::{Event, ZwpLinuxDmabufFeedbackV1 as Feedback},
    zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1 as Dmabuf,
};

// The compositor can render on a different GPU from the one driving HDMI.
#[derive(Default)]
struct Primary(Option<libc::dev_t>);
delegate_noop!(Primary: ignore Dmabuf);
impl Dispatch<wl_registry::WlRegistry, ()> for Primary {
    fn event(
        _: &mut Self,
        reg: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        q: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            if interface == "zwp_linux_dmabuf_v1" && version >= 4 {
                reg.bind::<Dmabuf, _, _>(name, 4, q, ())
                    .get_default_feedback(q, ());
            }
        }
    }
}
impl Dispatch<Feedback, ()> for Primary {
    fn event(
        state: &mut Self,
        _: &Feedback,
        event: Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let Event::MainDevice { device } = event {
            state.0 = device.try_into().ok().map(libc::dev_t::from_ne_bytes);
        }
    }
}
fn primary() -> Option<PathBuf> {
    std::env::var_os("WAYLAND_DISPLAY")?;
    let conn = Connection::connect_to_env().ok()?;
    let mut q = conn.new_event_queue();
    let mut state = Primary::default();
    conn.display().get_registry(&q.handle(), ());
    q.roundtrip(&mut state).ok()?;
    q.roundtrip(&mut state).ok()?;
    let dev = state.0?;
    fs::canonicalize(format!(
        "/sys/dev/char/{}:{}/device",
        libc::major(dev),
        libc::minor(dev)
    ))
    .ok()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    pub path: PathBuf,
    pub device: PathBuf,
    pub vendor: String,
    pub bus: String,
}
fn read(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path).unwrap_or_default().trim().into()
}
fn choose(root: &Path, renderer: impl FnOnce() -> Option<PathBuf>) -> Option<Card> {
    let mut cards = Vec::new();
    let mut enabled = Vec::new();
    for entry in fs::read_dir(root).ok()?.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(id) = name.strip_prefix("card") else {
            continue;
        };
        if let Some((card, _)) = name.split_once('-') {
            if read(path.join("enabled")) == "enabled" {
                enabled.push(card.to_owned());
            }
            continue;
        }
        if id.parse::<u32>().is_err() {
            continue;
        }
        let Ok(device) = fs::canonicalize(path.join("device")) else {
            continue;
        };
        let vendor = read(device.join("vendor"));
        let bus = read(device.join("uevent"))
            .lines()
            .find_map(|l| l.strip_prefix("PCI_SLOT_NAME="))
            .unwrap_or("")
            .to_owned();
        cards.push(Card {
            path,
            device,
            vendor,
            bus,
        });
    }
    if cards.len() < 2 {
        return cards.pop();
    }
    let primary = renderer();
    cards.into_iter().max_by_key(|card| {
        let name = card.path.file_name().unwrap().to_string_lossy();
        (
            Some(&card.device) == primary.as_ref(),
            enabled.iter().any(|s| s == &name),
            number(card.device.join("boot_vga")) == Some(1),
            !card.vendor.is_empty(),
            std::cmp::Reverse(card.path.clone()),
        )
    })
}
impl Card {
    pub fn detect() -> Option<Self> {
        choose(Path::new("/sys/class/drm"), primary)
    }
    pub fn model(&self) -> String {
        let product = read(self.device.join("product_name"));
        if !product.is_empty() {
            return product;
        }
        let id = self.device.to_string_lossy();
        let props = command(&[
            "0.4",
            "/usr/bin/udevadm",
            "info",
            "-q",
            "property",
            "-p",
            &id,
        ])
        .unwrap_or_default();
        let model = props
            .lines()
            .find_map(|l| l.strip_prefix("ID_MODEL_FROM_DATABASE="));
        let brand = match self.vendor.as_str() {
            "0x8086" => "Intel",
            "0x1002" => "AMD",
            "0x10de" => "NVIDIA",
            _ => "GPU",
        };
        if let Some(s) = model {
            let short = s
                .split_once('[')
                .and_then(|(_, s)| s.split_once(']'))
                .map_or(s, |(s, _)| s);
            if short.starts_with(brand) {
                short.to_owned()
            } else {
                format!("{brand} {short}")
            }
        } else if brand == "GPU" {
            brand.into()
        } else {
            format!("{brand} GPU")
        }
    }
    pub fn frequency(&self) -> Option<f64> {
        [
            "gt/gt0/rps_act_freq_mhz",
            "gt_act_freq_mhz",
            "gt_cur_freq_mhz",
            "device/tile0/gt0/freq0/act_freq",
            "device/tile0/gt0/freq0/cur_freq",
        ]
        .iter()
        .find_map(|p| number(self.path.join(p)))
        .map(|n| n as f64)
    }
    pub fn temperature(&self) -> Option<f64> {
        files(&format!(
            "{}/hwmon/hwmon*/temp1_input",
            self.device.display()
        ))
        .find_map(number)
        .map(|t| t as f64 / 1000.)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn switches_between_render_and_display_devices() {
        let dir = std::env::temp_dir().join(format!(
            "mc-drm-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&dir).unwrap();
        for (id, vendor) in [(0, "0x10de"), (1, "0x8086")] {
            let dev = dir.join(format!("card{id}/device"));
            fs::create_dir_all(&dev).unwrap();
            fs::write(dev.join("vendor"), vendor).unwrap();
        }
        fs::create_dir(dir.join("card0-HDMI-A-1")).unwrap();
        fs::write(dir.join("card0-HDMI-A-1/enabled"), "enabled").unwrap();
        assert_eq!(choose(&dir, || None).unwrap().vendor, "0x10de");
        assert_eq!(
            choose(&dir, || Some(dir.join("card1/device")))
                .unwrap()
                .vendor,
            "0x8086"
        );
        fs::remove_dir_all(dir.join("card0")).unwrap();
        assert_eq!(choose(&dir, || None).unwrap().vendor, "0x8086");
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    #[ignore = "Requires an active Wayland desktop with DMA-BUF feedback"]
    fn live_renderer() {
        let device = primary().unwrap();
        println!("{}", device.display());
        assert_eq!(Card::detect().unwrap().device, device);
    }
}

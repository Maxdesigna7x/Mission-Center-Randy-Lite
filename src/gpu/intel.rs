use super::files;
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    time::Instant,
};

// Render-engine time for readable DRM clients. Multiple FDs can share a client.
#[derive(Default)]
pub struct Render {
    paths: Vec<PathBuf>,
    scanned: Option<Instant>,
    previous: HashMap<u64, (u64, Option<u64>)>,
    last: Option<Instant>,
}
fn client(text: &str, bus: &str) -> Option<(u64, u64, Option<u64>)> {
    let field = |key: &str| {
        text.lines()
            .find_map(|s| s.strip_prefix(key))
            .map(str::trim)
    };
    if field("drm-pdev:")? != bus {
        return None;
    }
    let id = field("drm-client-id:")?.parse().ok()?;
    if let Some(value) = field("drm-engine-render:") {
        return Some((id, value.strip_suffix(" ns")?.parse().ok()?, None));
    }
    Some((
        id,
        field("drm-cycles-rcs:")?.parse().ok()?,
        Some(field("drm-total-cycles-rcs:")?.parse().ok()?),
    ))
}
impl Render {
    pub fn usage(&mut self, card: &Path, bus: &str) -> Option<f64> {
        if bus.is_empty() {
            return None;
        }
        if self.scanned.is_none_or(|t| t.elapsed().as_secs() >= 5) {
            self.paths.clear();
            let nodes: Vec<_> = fs::read_dir(card.join("device/drm"))
                .ok()?
                .flatten()
                .map(|e| Path::new("/dev/dri").join(e.file_name()))
                .collect();
            for dir in files("/proc/[0-9]*/fd") {
                let Ok(entries) = fs::read_dir(&dir) else {
                    continue;
                };
                for e in entries.flatten() {
                    if fs::read_link(e.path()).is_ok_and(|p| nodes.contains(&p)) {
                        self.paths
                            .push(dir.parent()?.join("fdinfo").join(e.file_name()))
                    }
                }
            }
            self.scanned = Some(Instant::now());
        }
        let mut counters = HashMap::new();
        for path in &self.paths {
            if let Some((id, v, total)) = fs::read_to_string(path)
                .ok()
                .and_then(|text| client(&text, bus))
            {
                counters.insert(id, (v, total));
            }
        }
        let now = Instant::now();
        let elapsed = self
            .last
            .replace(now)
            .map(|t| now.duration_since(t).as_nanos() as u64);
        let previous = std::mem::replace(&mut self.previous, counters);
        let mut load = None;
        for (id, (value, total)) in &self.previous {
            let Some((old, prev_total)) = previous.get(id) else {
                continue;
            };
            let dt = match (total, prev_total) {
                (Some(t), Some(o)) => t.checked_sub(*o),
                (None, None) => elapsed,
                _ => None,
            };
            if let (Some(delta), Some(span)) = (value.checked_sub(*old), dt.filter(|t| *t > 0)) {
                *load.get_or_insert(0.) += 100. * delta as f64 / span as f64;
            }
        }
        load.map(|v| v.min(100.))
    }
}
#[test]
fn render_counters_for_matching_pci_device() {
    let s = "drm-pdev: 0000:00:02.0\ndrm-client-id: 8\ndrm-engine-render: 200 ns";
    assert_eq!(client(s, "0000:00:02.0"), Some((8, 200, None)));
    assert_eq!(client(s, "0000:01:00.0"), None);
    let xe = s.replace(
        "drm-engine-render: 200 ns",
        "drm-cycles-rcs: 10\ndrm-total-cycles-rcs: 50",
    );
    assert_eq!(client(&xe, "0000:00:02.0"), Some((8, 10, Some(50))));
}

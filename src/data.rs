use crate::gpu;
use serde_json::Value;
use std::{
    collections::{HashMap, VecDeque},
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::{Instant, SystemTime, UNIX_EPOCH},
};
fn read(p: impl AsRef<Path>) -> String {
    fs::read_to_string(p).unwrap_or_default()
}
pub(crate) fn number(p: impl AsRef<Path>) -> Option<u64> {
    read(p).trim().parse().ok()
}
pub(crate) fn files(p: &str) -> impl Iterator<Item = PathBuf> {
    glob::glob(p).into_iter().flatten().flatten()
}
pub(crate) fn command(args: &[&str]) -> Option<String> {
    let o = Command::new("/usr/bin/timeout")
        .arg("-k")
        .arg("0.3")
        .args(args)
        .output()
        .ok()?;
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
}
#[derive(Clone, Copy, Debug)]
struct Ticks {
    total: u64,
    idle: u64,
    kernel: u64,
}
fn ticks(line: &str) -> Option<Ticks> {
    let mut f = line.split_whitespace().skip(1);
    let mut v = [0u64; 8];
    for n in &mut v {
        *n = f.next()?.parse().ok()?
    }
    Some(Ticks {
        total: v.iter().sum(),
        idle: v[3] + v[4],
        kernel: v[2] + v[5] + v[6],
    })
}
fn load(a: Ticks, b: Ticks) -> Option<[f64; 2]> {
    let total = a.total.checked_sub(b.total)?;
    if total == 0 {
        return None;
    }
    let busy = total.saturating_sub(a.idle.saturating_sub(b.idle));
    let k = a.kernel.saturating_sub(b.kernel).min(busy);
    Some([busy, k].map(|x| 100. * x as f64 / total as f64))
}
#[derive(Default)]
struct Sensors {
    freq: Vec<PathBuf>,
    temps: Vec<(bool, PathBuf)>,
}
impl Sensors {
    fn scan() -> Self {
        let mut s = Self {
            freq: files("/sys/devices/system/cpu/cpufreq/policy*/scaling_cur_freq").collect(),
            ..Self::default()
        };
        for hw in files("/sys/class/hwmon/hwmon*") {
            if !matches!(
                read(hw.join("name")).trim(),
                "coretemp" | "k10temp" | "zenpower" | "cpu_thermal"
            ) {
                continue;
            }
            for p in files(&format!("{}/temp*_input", hw.display())) {
                let label = read(p.to_string_lossy().replace("_input", "_label"));
                s.temps.push((
                    label.contains("Package") || matches!(label.trim(), "Tctl" | "Tdie"),
                    p,
                ));
            }
        }
        if s.temps.iter().any(|(preferred, _)| *preferred) {
            s.temps.retain(|(preferred, _)| *preferred);
        }
        s
    }
    fn temperature(&self) -> Option<f64> {
        self.temps
            .iter()
            .filter_map(|(preferred, p)| {
                let v = number(p)?;
                (0 < v && v < 150000).then_some((*preferred, v))
            })
            .max()
            .map(|(_, v)| v as f64 / 1000.)
    }
    fn freq(&self) -> Option<f64> {
        let mut n = 0;
        let mut sum = 0;
        for f in &self.freq {
            if let Some(v) = number(f).filter(|v| *v > 0) {
                n += 1;
                sum += v
            }
        }
        (n > 0).then(|| sum as f64 / n as f64 / 1e6)
    }
}
fn memory(s: &str) -> [u64; 4] {
    let value = |key: &str| {
        s.lines()
            .find_map(|l| {
                l.strip_prefix(key)?
                    .split_whitespace()
                    .next()?
                    .parse::<u64>()
                    .ok()
            })
            .map(|x| x * 1024)
    };
    let total = value("MemTotal:").unwrap_or(0);
    let avail = value("MemAvailable:")
        .or_else(|| value("MemFree:"))
        .unwrap_or(0);
    [
        total,
        total.saturating_sub(avail),
        value("Committed_AS:").unwrap_or(0),
        value("Dirty:").unwrap_or(0),
    ]
}
pub const BLUE: u32 = 0x338AE8;
pub const MEM: u32 = 0x64D0FF;
pub const GREEN: u32 = 0xDF5FFF;
pub const DISK: u32 = 0x8AE43D;
pub const NET: u32 = 0xFF4848;
pub type Line = VecDeque<(f64, f64)>;
pub fn clock() -> f64 {
    gtk::glib::monotonic_time() as f64 / 1e6
}
#[derive(Clone, Default)]
pub struct Device {
    pub id: String,
    pub title: String,
    pub model: String,
    pub extra: String,
    net: [String; 4],

    pub color: u32,
    pub ink: u32,
    pub lines: Vec<Line>,
    pub vram_total_mib: Option<u64>,
    gpu_identity: String,
    pub stamp: f64,
    pub value: String,
    pub sub: String,
    pub fields: Vec<(&'static str, String)>,
    pub graphs: Vec<&'static str>,
}
impl Device {
    fn apply_gpu(&mut self, g: &gpu::GpuSample) {
        let d = self;
        if d.gpu_identity != g.identity {
            if !d.gpu_identity.is_empty() || d.model != g.name {
                d.lines.iter_mut().for_each(Line::clear);
            }
            d.vram_total_mib = None;
            d.gpu_identity.clone_from(&g.identity);
        }
        d.graphs[1] = if g.integrated {
            "Frecuencia GPU"
        } else {
            "Memoria de vídeo"
        };
        if !g.name.is_empty() {
            d.model.clone_from(&g.name);
        }
        if let Some(v) = g.usage {
            d.push(0, v)
        }
        d.value = pct(g.usage);
        let t = temp(g.temperature);
        if let Some(v) = g.temperature {
            d.push(2, v)
        }
        let used = g.used_mib;
        // Keep the last valid capacity across transient driver read failures.
        if let Some(total) = g.total_mib.filter(|&m| m > 0) {
            d.vram_total_mib = Some(total);
        }
        let total = d.vram_total_mib;

        if g.integrated {
            if let Some(mhz) = g.core {
                d.push(1, mhz / 1000.);
            }
        } else if let Some(v) = used {
            d.push(1, v as f64 / 1024.)
        }
        let size = |x: Option<u64>| x.map(|m| gib(m * 1048576)).unwrap_or("—".into());
        let short = d
            .model
            .trim_start_matches("NVIDIA ")
            .trim_start_matches("GeForce ");
        d.sub = if let Some(n) = total {
            format!("{} {:.0}GB", short, n as f64 / 1024.)
        } else {
            short.into()
        };
        let metric = |val: Option<f64>, unit: &str| {
            val.map(|v| {
                if unit == "W" {
                    format!("{:.1} W", v / 1000.)
                } else {
                    format!("{:.2} GHz", v / 1000.)
                }
            })
            .unwrap_or("—".into())
        };
        d.fields = vec![
            ("Reloj", metric(g.core, "GHz")),
            ("Consumo", metric(g.power, "W")),
            if g.integrated {
                ("Memoria gráfica", "Compartida".into())
            } else {
                ("VRAM en uso", size(used))
            },
            ("Reloj de memoria", metric(g.vram, "GHz")),
            ("Temperatura", t),
            ("Límite de potencia", metric(g.limit, "W")),
            if g.integrated {
                ("Tipo de GPU", "Integrada".into())
            } else {
                ("VRAM total", size(total))
            },
            ("Máx. de memoria", metric(g.max_vram, "GHz")),
        ];
    }
    pub fn net_strength(&self) -> u32 {
        self.net[1].trim_end_matches('%').parse().unwrap_or(0)
    }
    fn new(id: &str, title: &str, model: &str, color: u32, graphs: Vec<&'static str>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            model: model.into(),
            color,
            ink: color,
            lines: vec![Line::new(); graphs.len()],
            graphs,
            value: "—".into(),
            ..Default::default()
        }
    }
    fn push(&mut self, n: usize, v: f64) {
        let Some(line) = self.lines.get_mut(n) else {
            return;
        };
        // Retain one extra interval for the moving edge, including after rate changes.
        while line.len() > 1 && (line[1].0 < self.stamp - 65. || line.len() >= 300) {
            line.pop_front();
        }
        line.push_back((self.stamp, v));
    }
    pub fn last(&self, n: usize) -> Option<f64> {
        self.lines.get(n)?.back().map(|p| p.1)
    }
}
fn gib(n: u64) -> String {
    format!("{:.1} GiB", n as f64 / 1073741824.)
}
pub fn rate(n: f64) -> String {
    if n >= 1e9 {
        format!("{:.1} GB/s", n / 1e9)
    } else if n >= 1e6 {
        format!("{:.1} MB/s", n / 1e6)
    } else {
        format!("{:.1} KB/s", n / 1e3)
    }
}
pub fn pct(n: Option<f64>) -> String {
    n.map(|x| format!("{x:.0}%")).unwrap_or("—".into())
}
fn temp(v: Option<f64>) -> String {
    v.map(|x| format!("{x:.0} °C")).unwrap_or("—".into())
}
fn delta(
    prev: &mut HashMap<String, Vec<u64>>,
    id: &str,
    now: Vec<u64>,
    secs: f64,
) -> Option<Vec<f64>> {
    let old = prev.insert(id.into(), now.clone())?;
    Some(
        now.iter()
            .zip(old)
            .map(|(a, b)| a.saturating_sub(b) as f64 / secs.max(0.01))
            .collect(),
    )
}
fn stat() -> Vec<Ticks> {
    read("/proc/stat")
        .lines()
        .take_while(|l| l.starts_with("cpu"))
        .filter_map(ticks)
        .collect()
}
fn history() -> Vec<Value> {
    let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") else {
        return vec![];
    };
    let p = Path::new(&dir).join("randy-monitor-v1.json");
    if !p
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() < 524288)
    {
        return vec![];
    }
    let mut v: Vec<Value> = serde_json::from_str(&read(p)).unwrap_or_default();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64();
    v.retain(|x| {
        x["time"]
            .as_f64()
            .is_some_and(|t| (0.0..61.).contains(&(now - t)))
    });
    if v.last()
        .and_then(|p| p["time"].as_f64())
        .is_none_or(|t| now - t > 3.)
    {
        v.clear()
    }
    v
}
fn key(s: &str, k: &str) -> u64 {
    s.lines()
        .find_map(|l| l.strip_prefix(k)?.split_whitespace().next()?.parse().ok())
        .unwrap_or(0)
}
fn uptime() -> String {
    let t = read("/proc/uptime")
        .split('.')
        .next()
        .unwrap_or("")
        .parse::<u64>()
        .unwrap_or(0);
    format!("{}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)
}
pub struct Monitor {
    pub devices: Vec<Device>,
    cpu: Vec<Ticks>,
    sensors: Sensors,
    prev: HashMap<String, Vec<u64>>,
    at: Instant,
    physical: usize,
    base: String,
    l3: String,
    ram: String,
    net_at: Option<Instant>,
    disk_cap: HashMap<String, String>,
    disk_hwmon: HashMap<String, PathBuf>,
    disk_temp: HashMap<String, f64>,
    disk_temp_at: Option<Instant>,

    smart: HashMap<String, f64>,
    smart_at: Option<Instant>,
}
fn ram_info(raw: &str) -> String {
    let mut slots = raw
        .lines()
        .find_map(|s| {
            s.strip_prefix("E:MEMORY_ARRAY_NUM_DEVICES=")?
                .parse::<usize>()
                .ok()
        })
        .unwrap_or(0);
    let mut used = 0;
    let mut kind = "";
    let mut speed = "";
    for line in raw
        .lines()
        .filter_map(|s| s.strip_prefix("E:MEMORY_DEVICE_"))
    {
        let Some((idx, field)) = line.split_once('_') else {
            continue;
        };
        if let Ok(n) = idx.parse::<usize>() {
            slots = slots.max(n + 1)
        }
        if let Some(size) = field.strip_prefix("SIZE=") {
            used += usize::from(size.parse::<u64>().unwrap_or(0) > 0)
        }
        if let Some(t) = field.strip_prefix("TYPE=") {
            kind = t
        }
        if let Some(v) = field.strip_prefix("CONFIGURED_SPEED_MTS=") {
            speed = v
        }
    }
    let mut parts = vec![];
    if !kind.is_empty() {
        parts.push(kind.to_string())
    }
    if !speed.is_empty() {
        parts.push(format!("{speed} MT/s"))
    }
    if used > 0 {
        parts.push(format!("{used}/{slots} ranuras"))
    }
    parts.join("  ·  ")
}
fn network(id: &str, wifi: bool) -> [String; 4] {
    let mut result = std::array::from_fn(|_| "—".to_string());
    let ip = command(&["0.5", "/usr/bin/ip", "-o", "addr", "show", "dev", id]).unwrap_or_default();
    for line in ip.lines() {
        let mut it = line.split_whitespace().skip(2);
        let family = it.next();
        let addr = it.next().unwrap_or("").split('/').next().unwrap_or("");
        match family {
            Some("inet") => result[3] = addr.into(),
            Some("inet6") if !wifi => result[2] = addr.into(),
            _ => {}
        }
    }
    if wifi {
        let out = command(&[
            "0.8",
            "/usr/bin/nmcli",
            "-t",
            "-e",
            "no",
            "-f",
            "IN-USE,SIGNAL,FREQ,SSID",
            "device",
            "wifi",
            "list",
            "ifname",
            id,
            "--rescan",
            "no",
        ])
        .unwrap_or_default();
        if let Some(row) = out.lines().find_map(|s| s.strip_prefix("*:")) {
            let mut v = row.splitn(3, ':');
            result[1] = format!("{}%", v.next().unwrap_or("—"));
            result[2] = v.next().unwrap_or("—").into();
            result[0] = v.next().unwrap_or("—").into();
        }
    } else {
        result[0] = id.into();
        if let Some(n) = number(format!("/sys/class/net/{id}/speed")) {
            result[1] = format!("{n} Mb/s")
        }
    }
    result
}
#[test]
fn slots() {
    assert_eq!(ram_info("E:MEMORY_DEVICE_0_SIZE=8000\nE:MEMORY_DEVICE_0_TYPE=DDR4\nE:MEMORY_DEVICE_0_CONFIGURED_SPEED_MTS=3000\nE:MEMORY_DEVICE_1_SIZE=0"),"DDR4  ·  3000 MT/s  ·  1/2 ranuras");
}
impl Monitor {
    pub fn new() -> Self {
        let info = read("/proc/cpuinfo");
        let name = info
            .lines()
            .find(|l| l.starts_with("model name"))
            .and_then(|l| l.split_once(':'))
            .map(|(_, v)| v.trim().replace("(R)", "®").replace("(TM)", "™"))
            .unwrap_or("Procesador".into());
        let cpu = stat();
        let physical = info
            .split("\n\n")
            .filter_map(|section| {
                let field = |k: &str| {
                    section
                        .lines()
                        .find(|l| l.starts_with(k))
                        .and_then(|l| l.split_once(':'))
                        .map(|(_, v)| v.trim())
                };
                Some((field("physical id")?, field("core id")?))
            })
            .collect::<std::collections::HashSet<_>>()
            .len();
        let hist = history();
        let gpu_name = hist
            .last()
            .and_then(|p| p["name"].as_str())
            .unwrap_or("Gráficos");
        let mut dev = vec![
            Device::new(
                "cpu",
                "CPU",
                &name,
                BLUE,
                vec!["Uso del procesador"; cpu.len().max(1)],
            ),
            Device::new(
                "mem",
                "Memoria",
                "RAM",
                MEM,
                vec!["Uso de memoria", "Disponible", "Caché"],
            ),
        ];
        let mut disk_cap = HashMap::new();
        let mut disk_hwmon = HashMap::new();
        for p in files("/sys/block/*") {
            let id = p.file_name().unwrap().to_string_lossy().to_string();
            let size = number(p.join("size")).unwrap_or(0);
            if !p.join("device").exists() || size == 0 {
                continue;
            }
            disk_cap.insert(id.clone(), gib(size * 512));
            if let Some(hw) = files(&format!("{}/device/hwmon*/temp1_input", p.display())).next() {
                disk_hwmon.insert(id.clone(), hw);
            }
            let kind = if id.starts_with("nvme") {
                "NVMe"
            } else if number(p.join("queue/rotational")) == Some(1) {
                "HDD"
            } else {
                "SSD"
            };
            let model = read(p.join("device/model"));
            dev.push(Device::new(
                &id,
                &format!("{kind} {}", dev.len() - 2),
                model.trim(),
                DISK,
                vec!["Tiempo de actividad", "Lectura", "Escritura"],
            ));
        }
        for p in files("/sys/class/net/*") {
            if !p.join("device").exists() {
                continue;
            }
            let title = if p.join("wireless").exists() {
                "Wi-Fi"
            } else {
                "Ethernet"
            };
            let id = p.file_name().unwrap().to_string_lossy();
            dev.push(Device::new(
                &id,
                title,
                &id,
                NET,
                vec!["Tráfico total", "Descarga", "Subida"],
            ));
        }
        dev.push(Device::new(
            "gpu",
            "GPU",
            gpu_name,
            GREEN,
            vec!["Uso de GPU", "Memoria de vídeo", "Temperatura"],
        ));
        let epoch = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs_f64()
            - clock();
        for point in hist.iter() {
            let Some(t) = point["time"].as_f64() else {
                continue;
            };
            for d in &mut dev {
                d.stamp = t - epoch;
            }
            if let Some(c) = point["cpu"].as_array().filter(|a| a.len() == cpu.len()) {
                for (i, pair) in c.iter().enumerate() {
                    if let Some(x) = pair[0].as_f64() {
                        dev[0].push(i, x)
                    }
                }
            }
            if let (Some(total), Some(used)) =
                (point["memory"][0].as_f64(), point["memory"][1].as_f64())
            {
                if total > 0. {
                    dev[1].push(0, used * 100. / total);
                    dev[1].push(1, (total - used) / 1073741824.);
                }
            }
            if let Some(v) = point["gpu"]
                .as_f64()
                .filter(|_| point["name"].as_str() == Some(gpu_name))
            {
                dev.last_mut().unwrap().push(0, v)
            }
        }
        let base = number("/sys/devices/system/cpu/cpu0/cpufreq/base_frequency")
            .map(|v| format!("{:.2} GHz", v as f64 / 1e6))
            .unwrap_or("—".into());
        let l3 = format!(
            "{} MiB",
            key(
                &read("/sys/devices/system/cpu/cpu0/cache/index3/size").replace("K", ""),
                ""
            ) / 1024
        );

        let mut m = Self {
            devices: dev,
            cpu,
            sensors: Sensors::scan(),
            prev: HashMap::new(),
            at: Instant::now(),
            physical,
            base,
            l3,
            ram: ram_info(&read("/run/udev/data/+dmi:id")),
            net_at: None,
            disk_cap,
            disk_hwmon,
            disk_temp: HashMap::new(),
            disk_temp_at: None,

            smart: HashMap::new(),
            smart_at: None,
        };
        m.update(None, true);
        m
    }
    pub fn update(&mut self, gpu: Option<&gpu::GpuSample>, initial: bool) {
        let now = Instant::now();
        let dt = now.duration_since(self.at).as_secs_f64();
        self.at = now;
        let mem = read("/proc/meminfo");
        let [total, used, committed, dirty] = memory(&mem);
        let query = gpu.is_some() && self.net_at.is_none_or(|t| t.elapsed().as_secs() >= 4);
        if query {
            self.net_at = Some(now)
        }
        if gpu.is_some() && self.disk_temp_at.is_none_or(|t| t.elapsed().as_secs() >= 4) {
            self.disk_temp_at = Some(now);
            self.disk_temp.clear();
            for id in self.disk_cap.keys() {
                let value = self.disk_hwmon.get(id).and_then(number).or_else(|| {
                    // Sensor paths can change after suspend or a driver reload.
                    files(&format!("/sys/block/{id}/device/hwmon*/temp1_input")).find_map(|path| {
                        let value = number(&path)?;
                        self.disk_hwmon.insert(id.clone(), path);
                        Some(value)
                    })
                });
                if let Some(v) = value {
                    self.disk_temp.insert(id.clone(), v as f64 / 1000.);
                }
            }
        }
        if self.disk_temp.len() < self.disk_cap.len()
            && gpu.is_some()
            && self.smart_at.is_none_or(|t| t.elapsed().as_secs() >= 30)
        {
            self.smart_at = Some(now);
            self.smart = command(&["0.7", "/usr/bin/udisksctl", "dump"])
                .map(|dump| smart_readings(&dump))
                .unwrap_or_default();
        }
        let stamp = clock();
        for d in &mut self.devices {
            d.stamp = stamp;
            match d.id.as_str() {
                "cpu" => {
                    if !initial {
                        let cur = stat();
                        for (i, (a, b)) in cur.iter().zip(&self.cpu).enumerate() {
                            if let Some(v) = load(*a, *b) {
                                d.push(i, v[0])
                            }
                        }
                        self.cpu = cur;
                    }
                    let freq = self
                        .sensors
                        .freq()
                        .map(|v| format!("{v:.2} GHz"))
                        .unwrap_or("—".into());
                    let temperature = temp(self.sensors.temperature());
                    let mut power = "—".to_string();
                    if let Some(n) = number("/sys/class/powercap/intel-rapl:0/energy_uj") {
                        if let Some(old) = self.prev.insert("energy".into(), vec![n]) {
                            if n >= old[0] {
                                power = format!("{:.1} W", (n - old[0]) as f64 / 1e6 / dt.max(0.01))
                            }
                        }
                    }
                    d.value = pct(d.last(0));
                    d.sub = d
                        .model
                        .split_whitespace()
                        .find(|w| w.starts_with('i') && w.contains('-'))
                        .unwrap_or(&d.model)
                        .into();
                    d.fields = vec![
                        ("Velocidad", freq),
                        ("Temperatura", temperature),
                        ("Potencia", power),
                        ("Tiempo activo", uptime()),
                        (
                            "Núcleos",
                            if self.physical > 0 {
                                self.physical.to_string()
                            } else {
                                "—".into()
                            },
                        ),
                        ("Hilos", self.cpu.len().saturating_sub(1).to_string()),
                        ("Frecuencia base", self.base.clone()),
                        ("Caché L3", self.l3.clone()),
                    ];
                }
                "mem" => {
                    let percent = used as f64 * 100. / total.max(1) as f64;
                    let cache = key(&mem, "Cached:") * 1024;
                    if !initial || d.lines[0].is_empty() {
                        d.push(0, percent);
                        d.push(1, (total - used) as f64 / 1073741824.);
                    }
                    d.push(2, cache as f64 / 1073741824.);
                    d.value = pct(Some(percent));
                    d.model = format!("{} de RAM", gib(total));
                    d.extra = self.ram.clone();
                    d.sub = format!("{:.1} / {}", used as f64 / 1073741824., gib(total));
                    d.fields = vec![
                        ("En uso", gib(used)),
                        ("Disponible", gib(total - used)),
                        ("Caché", gib(cache)),
                        ("Total", gib(total)),
                        ("Comprometida", gib(committed)),
                        ("Pendiente", format!("{} MiB", dirty / 1048576)),
                        (
                            "Swap en uso",
                            gib(
                                key(&mem, "SwapTotal:").saturating_sub(key(&mem, "SwapFree:"))
                                    * 1024,
                            ),
                        ),
                        ("Swap total", gib(key(&mem, "SwapTotal:") * 1024)),
                    ];
                }
                "gpu" => {
                    d.value = pct(d.last(0));
                    if let Some(g) = gpu {
                        d.apply_gpu(g);
                    } else {
                        d.sub = d.model.clone()
                    }
                }
                _ if d.color == NET => {
                    let base = Path::new("/sys/class/net").join(&d.id);
                    let rx = number(base.join("statistics/rx_bytes")).unwrap_or(0);
                    let tx = number(base.join("statistics/tx_bytes")).unwrap_or(0);
                    let online = read(base.join("operstate")).trim() == "up";
                    if let Some(v) = delta(&mut self.prev, &d.id, vec![rx, tx], dt) {
                        d.push(0, v[0] + v[1]);
                        d.push(1, v[0]);
                        d.push(2, v[1]);
                    }
                    d.value = if online {
                        d.last(0).map(rate).unwrap_or("—".into())
                    } else {
                        "Sin conexión".into()
                    };
                    let wifi = d.title == "Wi-Fi";
                    if query && online {
                        d.net = network(&d.id, wifi)
                    }
                    if !online {
                        d.net = std::array::from_fn(|_| "—".into())
                    }
                    d.sub = if wifi && !matches!(d.net[0].as_str(), "" | "—") {
                        d.net[0].clone()
                    } else {
                        d.id.clone()
                    };
                    d.fields = vec![
                        ("Descarga", d.last(1).map(rate).unwrap_or("—".into())),
                        ("Subida", d.last(2).map(rate).unwrap_or("—".into())),
                        ("Recibido", gib(rx)),
                        ("Enviado", gib(tx)),
                        (
                            if wifi { "Red (SSID)" } else { "Interfaz" },
                            d.net[0].clone(),
                        ),
                        (if wifi { "Señal" } else { "Velocidad" }, d.net[1].clone()),
                        (if wifi { "Frecuencia" } else { "IPv6" }, d.net[2].clone()),
                        ("IPv4", d.net[3].clone()),
                    ];
                }
                _ => {
                    let base = Path::new("/sys/block").join(&d.id);
                    let stats: Vec<_> = read(base.join("stat"))
                        .split_whitespace()
                        .filter_map(|s| s.parse::<u64>().ok())
                        .collect();
                    if stats.len() < 10 {
                        d.value = "—".into();
                        continue;
                    }
                    if let Some(v) = delta(
                        &mut self.prev,
                        &d.id,
                        vec![stats[9], stats[2], stats[6]],
                        dt,
                    ) {
                        d.push(0, (v[0] / 10.).min(100.));
                        d.push(1, v[1] * 512.);
                        d.push(2, v[2] * 512.)
                    }
                    let t = temp(
                        self.disk_temp
                            .get(&d.id)
                            .or_else(|| self.smart.get(&d.id))
                            .copied(),
                    );
                    d.value = pct(d.last(0));
                    d.sub = d.model.clone();
                    d.fields = vec![
                        ("Lectura", d.last(1).map(rate).unwrap_or("—".into())),
                        ("Escritura", d.last(2).map(rate).unwrap_or("—".into())),
                        (
                            "Capacidad",
                            self.disk_cap
                                .get(&d.id)
                                .cloned()
                                .unwrap_or_else(|| "—".into()),
                        ),
                        ("Temperatura", t),
                        ("Dispositivo", d.id.clone()),
                        ("Lecturas", stats[0].to_string()),
                        ("Escrituras", stats[4].to_string()),
                        ("En curso", stats[8].to_string()),
                    ];
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cpu_usage() {
        let a = ticks("cpu 0 0 0 0 0 0 0 0 0").unwrap();
        let b = ticks("cpu 20 0 15 40 10 5 5 5 10").unwrap();
        assert_eq!(load(b, a), Some([50., 25.]));
        assert_eq!(load(a, b), None);
    }
    #[test]
    fn memory_available() {
        assert_eq!(
            memory("MemTotal: 100 kB\nMemAvailable: 25 kB\nMemFree: 10 kB")[1],
            75 * 1024
        )
    }
    #[test]
    fn rates_reset() {
        let mut v = HashMap::new();
        assert!(delta(&mut v, "test", vec![1, 3], 1.).is_none());
        assert_eq!(delta(&mut v, "test", vec![9, 2], 2.), Some(vec![4., 0.]));
    }
    #[test]
    fn chart_window() {
        let mut d = Device::new("test", "test", "test", BLUE, vec!["test"]);
        for i in 0..90 {
            d.stamp = i as f64 / 2.;
            d.push(0, i as f64)
        }
        assert_eq!(d.lines[0].len(), 90);
        d.stamp = 100.;
        d.push(0, 89.);
        assert!(d.lines[0][1].0 >= 35.);
        assert_eq!(d.last(0), Some(89.));
    }
}

fn smart_readings(dump: &str) -> HashMap<String, f64> {
    let mut path = "";
    let mut drives = HashMap::new();
    let mut temps = HashMap::new();
    for line in dump.lines() {
        if line.starts_with('/') {
            path = line.trim_end_matches(':');
            continue;
        }
        let Some((key, value)) = line.trim().split_once(':') else {
            continue;
        };
        if key == "Drive" {
            if let Some(id) = path.strip_prefix("/org/freedesktop/UDisks2/block_devices/") {
                drives.insert(id, value.trim().trim_matches(char::from(39)));
            }
        } else if key == "SmartTemperature" {
            if let Ok(k) = value.trim().parse::<f64>() {
                if k > 200. {
                    temps.insert(path, k - 273.15);
                }
            }
        }
    }
    drives
        .into_iter()
        .filter_map(|(id, drive)| Some((id.to_owned(), *temps.get(drive)?)))
        .collect()
}
#[test]
fn smart_units() {
    let m=smart_readings("/org/freedesktop/UDisks2/block_devices/sda:\n Drive: '/drive/a'\n/drive/a:\n SmartTemperature: 310.0");
    assert_eq!(m["sda"].round(), 37.);
}

#[test]
fn gpu_change_resets_capacity_and_history() {
    let mut d = Device::new(
        "gpu",
        "GPU",
        "",
        GREEN,
        vec!["Uso de GPU", "Memoria de vídeo", "Temperatura"],
    );
    let mut nv = gpu::GpuSample {
        identity: "01:00.0".into(),
        name: "NVIDIA".into(),
        total_mib: Some(12288),
        used_mib: Some(1024),
        usage: Some(39.),
        temperature: Some(42.),
        ..Default::default()
    };
    d.apply_gpu(&nv);
    nv.total_mib = None;
    d.apply_gpu(&nv);
    assert_eq!(d.vram_total_mib, Some(12288));
    assert_eq!(d.last(1), Some(1.));
    let intel = gpu::GpuSample {
        identity: "00:02.0".into(),
        name: "Intel UHD".into(),
        integrated: true,
        core: Some(750.),
        ..Default::default()
    };
    d.apply_gpu(&intel);
    assert_eq!(d.vram_total_mib, None);
    assert_eq!(d.sub, "Intel UHD");
    assert_eq!(d.last(0), None);
    assert_eq!(d.last(2), None);
    assert_eq!(d.last(1), Some(0.75));
    assert_eq!(d.lines[1].len(), 1);
    assert_eq!(d.graphs[1], "Frecuencia GPU");
    assert!(!d.fields.iter().any(|(k, _)| k.contains("VRAM")));
    nv.total_mib = Some(12288);
    d.apply_gpu(&nv);
    assert_eq!(d.graphs[1], "Memoria de vídeo");
    assert_eq!(d.lines[1].len(), 1);
    assert_eq!(d.vram_total_mib, Some(12288));
}

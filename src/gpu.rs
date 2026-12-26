mod amd;
mod display;
mod intel;
use super::{command, files, number};
use libloading::Library;
use std::cell::RefCell;
use std::ffi::{c_char, c_void};

type Device = *mut c_void;

#[derive(Clone, Default)]
pub struct GpuSample {
    pub identity: String,
    pub integrated: bool,
    pub name: String,
    pub usage: Option<f64>,
    pub temperature: Option<f64>,
    pub used_mib: Option<u64>,
    pub total_mib: Option<u64>,
    pub core: Option<f64>,
    pub vram: Option<f64>,
    pub max_vram: Option<f64>,
    pub power: Option<f64>,
    pub limit: Option<f64>,
}

#[repr(C)]
#[derive(Default)]
struct Mem {
    total: u64,
    free: u64,
    used: u64,
}
#[repr(C)]
#[derive(Default)]
struct Mem2 {
    version: u32,
    total: u64,
    reserved: u64,
    free: u64,
    used: u64,
}
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Process {
    pid: u32,
    bytes: u64,
    gpu_instance: u32,
    compute_instance: u32,
}
// NVML reports one SM load per process and sample, in microseconds since epoch.
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Load {
    pid: u32,
    stamp: u64,
    sm: u32,
    mem: u32,
    enc: u32,
    dec: u32,
}

type Handle = unsafe extern "C" fn(u32, *mut Device) -> i32;
type Init = unsafe extern "C" fn() -> i32;
type Name = unsafe extern "C" fn(Device, *mut c_char, u32) -> i32;
type Temp = unsafe extern "C" fn(Device, u32, *mut u32) -> i32;
type Power = unsafe extern "C" fn(Device, *mut u32) -> i32;
type Util = unsafe extern "C" fn(Device, *mut [u32; 2]) -> i32;
type Memory = unsafe extern "C" fn(Device, *mut Mem) -> i32;
type Memory2 = unsafe extern "C" fn(Device, *mut Mem2) -> i32;
type GetProcs = unsafe extern "C" fn(Device, *mut u32, *mut Process) -> i32;
type QueryUtil = unsafe extern "C" fn(Device, *mut Load, *mut u32, u64) -> i32;

pub struct Nvidia {
    _lib: Library,
    device: Device,
    name: String,
    temp: Temp,
    util: Util,
    mem: Memory,
    mem2: Option<Memory2>,
    clock_info: Option<Temp>,
    power_usage: Option<Power>,
    gfx_procs: Option<GetProcs>,
    comp_procs: Option<GetProcs>,
    proc_util: Option<QueryUtil>,
    max_vram: Option<f64>,
    limit: Option<f64>,
    proc_buf: RefCell<Vec<Process>>,
    load_buf: RefCell<Vec<Load>>,
    shutdown: Init,
}
impl Drop for Nvidia {
    fn drop(&mut self) {
        unsafe {
            (self.shutdown)();
        }
    }
}
impl Nvidia {
    fn open(bus: &str) -> Option<Self> {
        // NVML's C ABI. Function pointers remain valid while _lib is held.
        unsafe {
            let lib = Library::new("libnvidia-ml.so.1").ok()?;
            let init = *lib.get::<Init>(b"nvmlInit_v2").ok()?;
            let shutdown = *lib.get::<Init>(b"nvmlShutdown").ok()?;
            type ByBus = unsafe extern "C" fn(*const c_char, *mut Device) -> i32;
            let slot = std::ffi::CString::new(bus).ok()?;
            let by_bus = lib.get::<ByBus>(b"nvmlDeviceGetHandleByPciBusId_v2").ok();
            let handle = lib.get::<Handle>(b"nvmlDeviceGetHandleByIndex_v2").ok();
            let name_fn = *lib.get::<Name>(b"nvmlDeviceGetName").ok()?;
            let temp = *lib.get::<Temp>(b"nvmlDeviceGetTemperature").ok()?;
            let util = *lib.get::<Util>(b"nvmlDeviceGetUtilizationRates").ok()?;
            let mem = *lib.get::<Memory>(b"nvmlDeviceGetMemoryInfo").ok()?;
            let mem2 = lib
                .get::<Memory2>(b"nvmlDeviceGetMemoryInfo_v2")
                .ok()
                .map(|s| *s);
            let clock_info = lib.get::<Temp>(b"nvmlDeviceGetClockInfo").ok().map(|s| *s);
            let max_clock_info = lib
                .get::<Temp>(b"nvmlDeviceGetMaxClockInfo")
                .ok()
                .map(|s| *s);
            let power_usage = lib
                .get::<Power>(b"nvmlDeviceGetPowerUsage")
                .ok()
                .map(|s| *s);
            let power_limit = lib
                .get::<Power>(b"nvmlDeviceGetPowerManagementLimit")
                .ok()
                .map(|s| *s);
            let gfx_procs = lib
                .get::<GetProcs>(b"nvmlDeviceGetGraphicsRunningProcesses_v3")
                .ok()
                .map(|s| *s);
            let comp_procs = lib
                .get::<GetProcs>(b"nvmlDeviceGetComputeRunningProcesses_v3")
                .ok()
                .map(|s| *s);
            let proc_util = lib
                .get::<QueryUtil>(b"nvmlDeviceGetProcessUtilization")
                .ok()
                .map(|s| *s);

            let mut device = std::ptr::null_mut();
            if init() != 0 {
                return None;
            }
            let found = if bus.is_empty() {
                handle.is_some_and(|f| f(0, &mut device) == 0)
            } else {
                by_bus.is_some_and(|f| f(slot.as_ptr(), &mut device) == 0)
            };
            if !found || device.is_null() {
                shutdown();
                return None;
            }
            let mut buf = [0u8; 96];
            let name = if name_fn(device, buf.as_mut_ptr().cast(), 96) == 0 {
                String::from_utf8_lossy(buf.split(|x| *x == 0).next()?).into_owned()
            } else {
                "NVIDIA GPU".into()
            };
            let max_vram = max_clock_info.and_then(|f| {
                let mut v = 0;
                (f(device, 2, &mut v) == 0).then_some(v as f64)
            });
            let limit = power_limit.and_then(|f| {
                let mut v = 0;
                (f(device, &mut v) == 0).then_some(v as f64)
            });
            Some(Self {
                _lib: lib,
                device,
                name,
                temp,
                util,
                mem,
                mem2,
                clock_info,
                power_usage,
                gfx_procs,
                comp_procs,
                proc_util,
                max_vram,
                limit,
                proc_buf: RefCell::new(Vec::new()),
                load_buf: RefCell::new(Vec::new()),
                shutdown,
            })
        }
    }
    fn sample(&self) -> Option<GpuSample> {
        let mut t = 0;
        let mut u = [0; 2];
        let mut m = Mem::default();
        let mut v = Mem2 {
            version: (2 << 24) | size_of::<Mem2>() as u32,
            ..Default::default()
        };
        unsafe {
            let temp = ((self.temp)(self.device, 0, &mut t) == 0).then_some(t as f64);
            let load = ((self.util)(self.device, &mut u) == 0).then_some(u[0] as f64);
            let ram = if self.mem2.is_some_and(|f| f(self.device, &mut v) == 0) {
                Some((v.used, v.total))
            } else if (self.mem)(self.device, &mut m) == 0 {
                Some((m.used, m.total))
            } else {
                None
            };
            if temp.is_none() && load.is_none() && ram.is_none() {
                return None;
            }
            let clock = |kind| {
                let f = self.clock_info?;
                let mut val = 0;
                (f(self.device, kind, &mut val) == 0).then_some(val as f64)
            };
            let power = self.power_usage.and_then(|f| {
                let mut val = 0;
                (f(self.device, &mut val) == 0).then_some(val as f64)
            });
            Some(GpuSample {
                name: self.name.clone(),
                identity: String::new(),
                integrated: false,
                usage: load,
                temperature: temp,
                used_mib: ram.map(|x| x.0.div_ceil(1048576)),
                total_mib: ram.map(|x| x.1.div_ceil(1048576)),
                core: clock(0),
                vram: clock(2),
                max_vram: self.max_vram,
                power,
                limit: self.limit,
            })
        }
    }
}
#[derive(Default)]
pub struct Sampler {
    card: Option<display::Card>,
    scanned: Option<std::time::Instant>,
    pub nvidia: Option<Nvidia>,
    model: String,
    intel: intel::Render,
    amd_apu: bool,
}
impl Sampler {
    fn refresh(&mut self) {
        if self.scanned.is_some_and(|t| t.elapsed().as_secs() < 5) {
            return;
        }
        let card = display::Card::detect();
        let same = self.scanned.is_some() && self.card == card;
        self.scanned = Some(std::time::Instant::now());
        if same && (self.nvidia.is_some() || card.as_ref().is_some_and(|c| c.vendor != "0x10de")) {
            return;
        }
        self.card = card;
        self.intel = intel::Render::default();
        self.nvidia = None;
        if self.card.as_ref().is_none_or(|c| c.vendor == "0x10de") {
            self.nvidia = Nvidia::open(self.card.as_ref().map_or("", |c| &c.bus));
        }
        self.amd_apu = self
            .card
            .as_ref()
            .filter(|c| c.vendor == "0x1002")
            .and_then(amd::integrated)
            .unwrap_or(false);
        self.model = self
            .nvidia
            .as_ref()
            .map(|n| n.name.clone())
            .or_else(|| self.card.as_ref().map(display::Card::model))
            .unwrap_or_else(|| "GPU".into());
    }
    pub fn sample(&mut self) -> GpuSample {
        self.refresh();
        let mut sample = self.read_sample();
        sample.identity = self
            .card
            .as_ref()
            .map(|c| c.device.display().to_string())
            .unwrap_or_else(|| sample.name.clone());
        sample
    }
    fn read_sample(&mut self) -> GpuSample {
        if let Some(sample) = self.nvidia.as_ref().and_then(Nvidia::sample) {
            return sample;
        }
        if self.nvidia.is_some() {
            self.nvidia = None;
            self.scanned = None;
        }
        let Some(card) = self.card.as_ref() else {
            return GpuSample {
                name: self.model.clone(),
                ..Default::default()
            };
        };
        if card.vendor == "0x10de" && !card.bus.is_empty() {
            if let Some(s) = command(&[
                "1.5",
                "/usr/bin/nvidia-smi",
                "-i",
                &card.bus,
                "--query-gpu=name,utilization.gpu,memory.used,memory.total,temperature.gpu",
                "--format=csv,noheader,nounits",
            ]) {
                let v: Vec<_> = s.split(',').map(str::trim).collect();
                if v.len() == 5 {
                    return GpuSample {
                        name: v[0].into(),
                        usage: v[1].parse().ok(),
                        used_mib: v[2].parse().ok(),
                        total_mib: v[3].parse().ok(),
                        temperature: v[4].parse().ok(),
                        ..Default::default()
                    };
                }
            }
        }
        if card.vendor == "0x1002" {
            return amd::sample(card, &self.model, self.amd_apu);
        }
        let intel = card.vendor == "0x8086";
        let mib = |key: &str| number(card.device.join(key)).map(|x| x / 1048576);
        let usage = number(card.device.join("gpu_busy_percent"))
            .map(|x| x as f64)
            .or_else(|| {
                if intel {
                    self.intel.usage(&card.path, &card.bus)
                } else {
                    None
                }
            });
        GpuSample {
            name: self.model.clone(),
            usage,
            integrated: intel && card.bus.ends_with(":00:02.0"),
            temperature: card.temperature(),
            core: if intel { card.frequency() } else { None },
            used_mib: mib("mem_info_vram_used"),
            total_mib: mib("mem_info_vram_total"),
            ..Default::default()
        }
    }
}

impl Nvidia {
    pub fn processes(&self) -> std::collections::HashMap<u32, u64> {
        let mut result = std::collections::HashMap::<u32, u64>::new();
        let mut entries = self.proc_buf.borrow_mut();
        if entries.len() < 512 {
            entries.resize(512, Process::default());
        }
        for get in [self.gfx_procs, self.comp_procs].into_iter().flatten() {
            let mut count = entries.len() as u32;
            // NVML v3 returns nvmlProcessInfo_t. A PID may have both contexts.
            unsafe {
                if get(self.device, &mut count, entries.as_mut_ptr()) != 0 {
                    continue;
                }
            }
            for p in entries
                .iter()
                .take(count as usize)
                .filter(|p| p.bytes != u64::MAX)
            {
                let size = result.entry(p.pid).or_default();
                *size = (*size).max(p.bytes);
            }
        }
        result
    }

    pub fn load_by_pid(&self, elapsed: f64) -> Option<std::collections::HashMap<u32, f64>> {
        let query = self.proc_util?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_micros() as u64;
        let since = now.saturating_sub((elapsed.clamp(1.1, 2.) * 1e6) as u64);
        let mut buf = self.load_buf.borrow_mut();
        if buf.len() < 1024 {
            buf.resize(1024, Load::default());
        }
        let mut n = buf.len() as u32;
        let status = unsafe { query(self.device, buf.as_mut_ptr(), &mut n, since) };
        if status == 6 {
            return Some(Default::default());
        }
        if status != 0 {
            return None;
        }
        let mut map = std::collections::HashMap::<u32, (u64, u32)>::new();
        for x in buf
            .iter()
            .take(n as usize)
            .filter(|x| x.sm <= 100 && x.stamp > since)
        {
            let e = map.entry(x.pid).or_default();
            if x.stamp >= e.0 {
                *e = (x.stamp, x.sm)
            }
        }
        Some(
            map.into_iter()
                .map(|(pid, (_, sm))| (pid, sm as f64))
                .collect(),
        )
    }
}

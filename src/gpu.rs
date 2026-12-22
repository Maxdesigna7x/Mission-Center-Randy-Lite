use super::{command, files, number};
use libloading::Library;
use serde_json::{json, Value};
use std::ffi::{c_char, c_void};
type Device = *mut c_void;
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
type Handle = unsafe extern "C" fn(u32, *mut Device) -> i32;
type Init = unsafe extern "C" fn() -> i32;
type Name = unsafe extern "C" fn(Device, *mut c_char, u32) -> i32;
type Temp = unsafe extern "C" fn(Device, u32, *mut u32) -> i32;
type Util = unsafe extern "C" fn(Device, *mut [u32; 2]) -> i32;
type Memory = unsafe extern "C" fn(Device, *mut Mem) -> i32;
type Memory2 = unsafe extern "C" fn(Device, *mut Mem2) -> i32;
pub struct Nvidia {
    _lib: Library,
    device: Device,
    name: String,
    temp: Temp,
    util: Util,
    mem: Memory,
    mem2: Option<Memory2>,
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
    pub fn open() -> Option<Self> {
        // NVML's C ABI. Function pointers remain valid while _lib is held.
        unsafe {
            let lib = Library::new("libnvidia-ml.so.1").ok()?;
            let init = *lib.get::<Init>(b"nvmlInit_v2").ok()?;
            let shutdown = *lib.get::<Init>(b"nvmlShutdown").ok()?;
            let handle = *lib.get::<Handle>(b"nvmlDeviceGetHandleByIndex_v2").ok()?;
            let name_fn = *lib.get::<Name>(b"nvmlDeviceGetName").ok()?;
            let temp = *lib.get::<Temp>(b"nvmlDeviceGetTemperature").ok()?;
            let util = *lib.get::<Util>(b"nvmlDeviceGetUtilizationRates").ok()?;
            let mem = *lib.get::<Memory>(b"nvmlDeviceGetMemoryInfo").ok()?;
            let mem2 = lib
                .get::<Memory2>(b"nvmlDeviceGetMemoryInfo_v2")
                .ok()
                .map(|s| *s);
            let mut device = std::ptr::null_mut();
            if init() != 0 {
                return None;
            }
            if handle(0, &mut device) != 0 || device.is_null() {
                shutdown();
                return None;
            }
            let mut buf = [0u8; 96];
            let name = if name_fn(device, buf.as_mut_ptr().cast(), 96) == 0 {
                String::from_utf8_lossy(buf.split(|x| *x == 0).next()?).into_owned()
            } else {
                "NVIDIA GPU".into()
            };
            Some(Self {
                _lib: lib,
                device,
                name,
                temp,
                util,
                mem,
                mem2,
                shutdown,
            })
        }
    }
    fn sample(&self) -> Option<Value> {
        let mut t = 0;
        let mut u = [0; 2];
        let mut m = Mem::default();
        let mut v = Mem2 {
            version: (2 << 24) | size_of::<Mem2>() as u32,
            ..Default::default()
        };
        unsafe {
            let temp = ((self.temp)(self.device, 0, &mut t) == 0).then_some(t);
            let load = ((self.util)(self.device, &mut u) == 0).then_some(u[0]);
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
            let clock = |key: &[u8], kind| {
                let f = self._lib.get::<Temp>(key).ok()?;
                let mut v = 0;
                (f(self.device, kind, &mut v) == 0).then_some(v)
            };
            let power = |key: &[u8]| {
                let f = self
                    ._lib
                    .get::<unsafe extern "C" fn(Device, *mut u32) -> i32>(key)
                    .ok()?;
                let mut v = 0;
                (f(self.device, &mut v) == 0).then_some(v)
            };
            Some(
                json!({"core":clock(b"nvmlDeviceGetClockInfo",0),"vram":clock(b"nvmlDeviceGetClockInfo",2),
                "max_core":clock(b"nvmlDeviceGetMaxClockInfo",0),"max_vram":clock(b"nvmlDeviceGetMaxClockInfo",2),
                "power":power(b"nvmlDeviceGetPowerUsage"),"limit":power(b"nvmlDeviceGetPowerManagementLimit"),"name":self.name,"usage":load,"temperature":temp,"used_mib":ram.map(|x|x.0.div_ceil(1048576)),"total_mib":ram.map(|x|x.1.div_ceil(1048576))}),
            )
        }
    }
}
pub fn sample(gpu: &Option<Nvidia>) -> Value {
    if let Some(v) = gpu.as_ref().and_then(Nvidia::sample) {
        return v;
    }
    if std::path::Path::new("/usr/bin/nvidia-smi").exists() {
        if let Some(s) = command(&[
            "1.5",
            "/usr/bin/nvidia-smi",
            "--query-gpu=name,utilization.gpu,memory.used,memory.total,temperature.gpu",
            "--format=csv,noheader,nounits",
        ]) {
            let v: Vec<_> = s
                .lines()
                .next()
                .unwrap_or("")
                .split(',')
                .map(str::trim)
                .collect();
            if v.len() == 5 {
                let n = |i: usize| v[i].parse::<f64>().ok();
                return json!({"name":v[0],"usage":n(1),"used_mib":n(2),"total_mib":n(3),"temperature":n(4)});
            }
        }
    }
    for dev in files("/sys/class/drm/card[0-9]*/device") {
        if !dev.join("gpu_busy_percent").exists() {
            continue;
        }
        let temp = files(&format!("{}/hwmon/hwmon*/temp1_input", dev.display())).find_map(number);
        let mib = |key: &str| number(dev.join(key)).map(|x| x as f64 / 1048576.);
        return json!({"name":"AMD GPU","usage":number(dev.join("gpu_busy_percent")),"temperature":temp.map(|x|x as f64/1000.),"used_mib":mib("mem_info_vram_used"),"total_mib":mib("mem_info_vram_total")});
    }
    json!({"name":"GPU","usage":null,"temperature":null,"used_mib":null,"total_mib":null})
}

impl Nvidia {
    pub fn processes(&self) -> std::collections::HashMap<u32, u64> {
        #[repr(C)]
        #[derive(Default, Clone, Copy)]
        struct Process {
            pid: u32,
            bytes: u64,
            gpu_instance: u32,
            compute_instance: u32,
        }
        type Get = unsafe extern "C" fn(Device, *mut u32, *mut Process) -> i32;
        let mut result = std::collections::HashMap::<u32, u64>::new();
        for key in [
            "nvmlDeviceGetGraphicsRunningProcesses_v3",
            "nvmlDeviceGetComputeRunningProcesses_v3",
        ] {
            let mut entries = vec![Process::default(); 512];
            let mut count = entries.len() as u32;
            // NVML v3 returns nvmlProcessInfo_t. A PID may have both contexts.
            unsafe {
                let Ok(get) = self._lib.get::<Get>(key.as_bytes()) else {
                    continue;
                };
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
impl Nvidia {
    pub fn load_by_pid(&self, elapsed: f64) -> Option<std::collections::HashMap<u32, f64>> {
        type Query = unsafe extern "C" fn(Device, *mut Load, *mut u32, u64) -> i32;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_micros() as u64;
        let since = now.saturating_sub((elapsed.clamp(1.1, 2.) * 1e6) as u64);
        let mut buf = vec![Load::default(); 1024];
        let mut n = buf.len() as u32;
        let status = unsafe {
            let query = self
                ._lib
                .get::<Query>(b"nvmlDeviceGetProcessUtilization")
                .ok()?;
            query(self.device, buf.as_mut_ptr(), &mut n, since)
        };
        if status == 6 {
            return Some(Default::default());
        }
        if status != 0 {
            return None;
        }
        let mut map = std::collections::HashMap::<u32, (u64, u32)>::new();
        for x in buf
            .into_iter()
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

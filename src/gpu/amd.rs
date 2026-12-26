// Linux UAPI amdgpu_drm.h. Query the selected render node once per
// adapter change. The amount of reserved VRAM cannot identify an APU.
use super::{display::Card, files, number, GpuSample};
use std::{fs, os::fd::AsRawFd, path::Path};

#[repr(C)]
struct Info {
    pointer: u64,
    size: u32,
    query: u32,
    args: [u32; 4],
}
#[repr(C)]
#[derive(Default)]
struct DevicePrefix {
    // Stable prefix of drm_amdgpu_info_device through pcie_gen.
    fields: [u64; 17],
    ids_flags: u64,
}
impl DevicePrefix {
    fn integrated(&self) -> bool {
        self.ids_flags & 1 != 0
    } // AMDGPU_IDS_FLAGS_FUSION
}
pub fn integrated(card: &Card) -> Option<bool> {
    if fs::read_link(card.device.join("driver"))
        .ok()?
        .file_name()?
        != "amdgpu"
    {
        return None;
    }
    let node = files(&format!("{}/drm/renderD[0-9]*", card.device.display())).next()?;
    let file = fs::File::open(Path::new("/dev/dri").join(node.file_name()?)).ok()?;
    let mut output = DevicePrefix::default();
    let req = Info {
        pointer: std::ptr::addr_of_mut!(output) as u64,
        size: size_of::<DevicePrefix>() as u32,
        query: 0x16,
        args: [0; 4],
    };
    // DRM_IOCTL_AMDGPU_INFO, AMDGPU_INFO_DEV_INFO. Both buffers stay
    // alive for the synchronous call. The driver limits writes to size.
    let rc = unsafe {
        libc::ioctl(
            file.as_raw_fd(),
            libc::_IOW::<Info>(b'd' as u32, 0x45),
            &req,
        )
    };
    (rc == 0).then(|| output.integrated())
}
fn dpm(path: &Path) -> Option<f64> {
    let text = fs::read_to_string(path).ok()?;
    let line = text.lines().find(|l| l.trim_end().ends_with('*'))?;
    let mhz = line
        .split_once(':')?
        .1
        .trim()
        .split_whitespace()
        .next()?
        .to_ascii_lowercase();
    mhz.strip_suffix("mhz")?.parse().ok()
}
pub fn sample(card: &Card, name: &str, apu: bool) -> GpuSample {
    let dev = &card.device;
    let hw = files(&format!("{}/hwmon/hwmon*", dev.display())).next();
    let sensor = |key: &str| number(hw.as_ref()?.join(key)).map(|x| x as f64);
    let clock = |key: &str, file: &str| {
        sensor(key)
            .map(|hz| hz / 1e6)
            .or_else(|| dpm(&dev.join(file)))
    };
    let mib = |key: &str| number(dev.join(key)).map(|bytes| bytes / 1048576);
    GpuSample {
        name: name.into(),
        integrated: apu,
        usage: number(dev.join("gpu_busy_percent"))
            .filter(|n| *n <= 100)
            .map(|x| x as f64),
        temperature: sensor("temp1_input").map(|x| x / 1000.),
        core: clock("freq1_input", "pp_dpm_sclk"),
        vram: clock("freq2_input", "pp_dpm_mclk"),
        power: sensor("power1_average")
            .or_else(|| sensor("power1_input"))
            .map(|v| v / 1000.),
        limit: sensor("power1_cap").map(|v| v / 1000.),
        used_mib: if apu { None } else { mib("mem_info_vram_used") },
        total_mib: if apu {
            None
        } else {
            mib("mem_info_vram_total").filter(|n| *n > 0)
        },
        ..Default::default()
    }
}
#[test]
fn radeon_and_ryzen_metrics() {
    assert_eq!(size_of::<Info>(), 32);
    assert_eq!(std::mem::offset_of!(DevicePrefix, ids_flags), 136);
    let dir = std::env::temp_dir().join(format!("radeon-test-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    fs::create_dir_all(dir.join("hwmon/hwmon2")).unwrap();
    for (key, value) in [
        ("gpu_busy_percent", "36"),
        ("mem_info_vram_total", "8589934592"),
        ("mem_info_vram_used", "1073741824"),
        ("hwmon/hwmon2/temp1_input", "51000"),
        ("hwmon/hwmon2/power1_average", "18500000"),
        ("pp_dpm_sclk", "0: 400Mhz\n1: 1600Mhz *"),
    ] {
        fs::write(dir.join(key), value).unwrap();
    }
    let card = Card {
        path: dir.clone(),
        device: dir.clone(),
        vendor: "0x1002".into(),
        bus: "0000:05:00.0".into(),
    };
    let mut info = DevicePrefix::default();
    let gpu = sample(&card, "AMD Radeon", info.integrated());
    assert_eq!((gpu.total_mib, gpu.used_mib), (Some(8192), Some(1024)));
    assert_eq!((gpu.temperature, gpu.power), (Some(51.), Some(18500.)));
    info.ids_flags = 5;
    let apu = sample(&card, "Ryzen Graphics", info.integrated());
    assert!(apu.integrated);
    assert_eq!((apu.total_mib, apu.used_mib), (None, None));
    assert_eq!((apu.core, apu.usage), (Some(1600.), Some(36.)));
    fs::remove_dir_all(dir).unwrap();
}

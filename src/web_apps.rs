// SPDX-License-Identifier: GPL-3.0-or-later
use gtk::glib;
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    fs,
    io::{BufReader, Read, Seek},
    path::{Path, PathBuf},
    time::SystemTime,
};

type SnssCache = HashMap<PathBuf, (Option<SystemTime>, u64, Vec<String>)>;
type DesktopCache = HashMap<String, Option<(String, String)>>;
thread_local! {
    static SNSS_CACHE: RefCell<SnssCache> = RefCell::new(HashMap::new());
    static DESKTOP_CACHE: RefCell<DesktopCache> = RefCell::new(HashMap::new());
}

fn valid(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| (b'a'..=b'p').contains(&b))
}
// Chromium SNSS v3. Only read window app IDs and close events.
// Seek past navigation records without loading their contents.
fn windows(mut file: impl Read + Seek) -> std::io::Result<HashSet<String>> {
    let mut header = [0; 8];
    file.read_exact(&mut header)?;
    let mut open = HashMap::new();
    if &header != b"SNSS\x03\0\0\0" {
        return Ok(HashSet::new());
    }
    let mut record = [0; 3];
    while file.read_exact(&mut record).is_ok() {
        let size = u16::from_le_bytes([record[0], record[1]]) as usize;
        if size == 0 {
            break;
        }
        let mut skip = size - 1;
        match record[2] {
            15 if size == 53 => {
                let mut data = [0; 52];
                file.read_exact(&mut data)?;
                skip = 0;
                if &data[12..17] == b"_crx_" {
                    if let Ok(id) = std::str::from_utf8(&data[17..49]) {
                        if valid(id) {
                            open.insert(data[4..8].to_vec(), id.to_string());
                        }
                    }
                }
            }
            17 if size >= 5 => {
                let mut key = [0; 4];
                file.read_exact(&mut key)?;
                skip -= 4;
                open.remove(&key[..]);
            }
            _ => {}
        }
        if skip > 0 {
            file.seek_relative(skip as i64)?;
        }
    }
    Ok(open.into_values().collect())
}

pub fn desktop(id: &str) -> Option<glib::KeyFile> {
    if id.contains('/') || id.is_empty() {
        return None;
    }
    let file = glib::KeyFile::new();
    file.load_from_file(
        glib::user_data_dir()
            .join("applications")
            .join(format!("{id}.desktop")),
        glib::KeyFileFlags::NONE,
    )
    .ok()?;
    Some(file)
}

pub fn active(pid: u32) -> Vec<(String, String, String)> {
    let mut result = vec![];
    if fs::read_link(format!("/proc/{pid}/exe")).ok().as_deref()
        != Some(Path::new("/opt/google/chrome/chrome"))
    {
        return result;
    }
    // Refresh launcher metadata periodically, including previously missing files.
    thread_local! {
        static LAST_REFRESH: RefCell<Option<std::time::Instant>> = const { RefCell::new(None) };
    }
    LAST_REFRESH.with(|last| {
        if last.borrow().is_none_or(|t| t.elapsed().as_secs() >= 30) {
            DESKTOP_CACHE.with(|cache| cache.borrow_mut().clear());
            last.replace(Some(std::time::Instant::now()));
        }
    });
    if let Ok(fds) = fs::read_dir(format!("/proc/{pid}/fd")) {
        for fd in fds.flatten() {
            let Ok(path) = fs::read_link(fd.path()) else {
                continue;
            };
            let Some(profile) = profile_for(&path) else {
                continue;
            };
            let Ok(file) = fs::File::open(&path) else {
                continue;
            };
            let Ok(meta) = file.metadata() else {
                continue;
            };
            if !meta.is_file() || meta.len() > 32 * 1024 * 1024 {
                continue;
            }
            let mtime = meta.modified().ok();
            let len = meta.len();
            let ids = SNSS_CACHE.with(|cache| {
                let mut cache = cache.borrow_mut();
                if let Some((cm, cl, cids)) = cache.get(&path) {
                    if *cm == mtime && *cl == len {
                        return Some(cids.clone());
                    }
                }
                let parsed: Vec<String> = windows(BufReader::new(file)).ok()?.into_iter().collect();
                cache.retain(|p, _| p.exists());
                cache.insert(path.clone(), (mtime, len, parsed.clone()));
                Some(parsed)
            });
            let Some(ids) = ids else { continue };
            for key in ids {
                let desktop_id = format!("chrome-{key}-{profile}");
                let entry = DESKTOP_CACHE.with(|cache| {
                    let mut cache = cache.borrow_mut();
                    cache
                        .entry(desktop_id.clone())
                        .or_insert_with(|| {
                            let info = desktop(&desktop_id)?;
                            let name = info.string("Desktop Entry", "Name").ok()?.to_string();
                            let icon = info
                                .string("Desktop Entry", "Icon")
                                .unwrap_or_default()
                                .to_string();
                            Some((name, icon))
                        })
                        .clone()
                });
                if let Some((name, icon)) = entry {
                    result.push((desktop_id, name, icon));
                }
            }
        }
    }
    result
}
fn profile_for(path: &Path) -> Option<&str> {
    let stamp = path.file_name()?.to_str()?.strip_prefix("Apps_")?;
    if stamp.is_empty() || !stamp.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let dir = path.parent()?;
    if dir.file_name()? != "Sessions" {
        return None;
    }
    dir.parent()?.file_name()?.to_str()
}
#[test]
fn live_windows_only() {
    let mut data = b"SNSS\x03\0\0\0".to_vec();
    let id = "abcdefghijklmnopabcdefghijklmnop";
    for key in [1, 2] {
        data.extend([53, 0, 15, 48, 0, 0, 0, key, 0, 0, 0, 37, 0, 0, 0]);
        data.extend(format!("_crx_{id}").bytes());
        data.extend([0; 3]);
    }
    data.extend([5, 0, 17, 1, 0, 0, 0]);
    assert_eq!(
        windows(std::io::Cursor::new(&data)).unwrap(),
        HashSet::from([id.to_string()])
    );
    data.extend([5, 0, 17, 2, 0, 0, 0]);
    assert!(windows(std::io::Cursor::new(data)).unwrap().is_empty());
}

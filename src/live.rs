//! Session-local, read-only telemetry for the dashboard. The worker never
//! accepts settings from this mapping and never waits for a slow reader.
use crate::{curve::Curve, settings::Settings};
use std::{
    ptr::null_mut,
    time::{SystemTime, UNIX_EPOCH},
};
use winapi::um::{
    handleapi::{CloseHandle, INVALID_HANDLE_VALUE},
    memoryapi::{
        CreateFileMappingW, MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, FILE_MAP_READ,
        FILE_MAP_WRITE,
    },
    synchapi::{CreateMutexW, OpenMutexW, ReleaseMutex, WaitForSingleObject},
    winnt::{HANDLE, PAGE_READWRITE},
};

const SIZE: usize = 16384;
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn name(suffix: &str) -> Vec<u16> {
    #[cfg(test)]
    let group =
        std::env::var("FANCTL_TEST_PARENT").unwrap_or_else(|_| std::process::id().to_string());
    #[cfg(not(test))]
    let group = "live";
    format!("Local\\fanctl-v2-{group}-{suffix}")
        .encode_utf16()
        .chain([0])
        .collect()
}
struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
impl Handle {
    fn new(h: HANDLE) -> Option<Self> {
        if h.is_null() {
            None
        } else {
            Some(Self(h))
        }
    }
}
pub struct Channel {
    mutex: Handle,
    mapping: Handle,
}
impl Channel {
    pub fn open(write: bool) -> Option<Self> {
        let m = name("lock");
        let f = name("data");
        unsafe {
            let mutex = Handle::new(if write {
                CreateMutexW(null_mut(), 0, m.as_ptr())
            } else {
                OpenMutexW(0x100001, 0, m.as_ptr())
            })?;
            let mapping = Handle::new(if write {
                CreateFileMappingW(
                    INVALID_HANDLE_VALUE,
                    null_mut(),
                    PAGE_READWRITE,
                    0,
                    SIZE as u32,
                    f.as_ptr(),
                )
            } else {
                OpenFileMappingW(FILE_MAP_READ, 0, f.as_ptr())
            })?;
            Some(Self { mutex, mapping })
        }
    }
    fn transfer(&self, bytes: &mut [u8; SIZE], write: bool) -> bool {
        // The view is mapped for exactly SIZE bytes. Copy only while holding
        // the mutex, then release it before parsing or rendering.
        unsafe {
            if !matches!(
                WaitForSingleObject(self.mutex.0, if write { 0 } else { 20 }),
                0 | 128
            ) {
                return false;
            }
            let ptr = MapViewOfFile(
                self.mapping.0,
                if write { FILE_MAP_WRITE } else { FILE_MAP_READ },
                0,
                0,
                SIZE,
            );
            if !ptr.is_null() {
                if write {
                    std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.cast(), SIZE);
                } else {
                    std::ptr::copy_nonoverlapping(ptr.cast(), bytes.as_mut_ptr(), SIZE);
                }
                UnmapViewOfFile(ptr);
            }
            ReleaseMutex(self.mutex.0);
            !ptr.is_null()
        }
    }
    pub fn send(&self, s: &Snapshot) {
        let text = s.encode();
        let mut buf = [0; SIZE];
        if text.len() >= SIZE {
            return;
        }
        buf[..text.len()].copy_from_slice(text.as_bytes());
        self.transfer(&mut buf, true);
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub pid: u32,
    pub revision: u64,
    pub folder: String,
    pub curve: Curve,
    pub prefs: Settings,
    pub state: u8,
    pub temp: Option<u8>,
    pub left: u64,
    pub rejected: bool,
    pub failsafe: bool,
    pub builtin: bool,
}
impl Snapshot {
    fn encode(&self) -> String {
        let mut curve = self.curve.clone();
        curve.comments.retain(|s| s.starts_with("# preset: "));
        format!(
            "{} {} {} {} {} {} {} {} {}\n{}\n{}--\n{}",
            now(),
            self.pid,
            self.revision,
            self.state,
            self.temp.unwrap_or(0),
            self.left,
            self.rejected as u8,
            self.failsafe as u8,
            self.builtin as u8,
            self.folder,
            self.prefs.encode(),
            curve.encode()
        )
    }
    fn parse(text: &str) -> Option<Self> {
        let (header, body) = text.split_once('\n')?;
        let (folder, body) = body.split_once('\n')?;
        let (prefs, curve) = body.split_once("--\n")?;
        let mut fields = header.split_whitespace();
        let stamp = fields.next()?.parse().ok()?;
        if now().abs_diff(stamp) > 10 {
            return None;
        }
        let pid = fields.next()?.parse().ok()?;
        let revision = fields.next()?.parse().ok()?;
        let state = fields.next()?.parse().ok()?;
        if state > 3 {
            return None;
        }
        let temp = Some(fields.next()?.parse().ok()?).filter(|&t| crate::smm::valid(t));
        let left = fields.next()?.parse().ok()?;
        let rejected = fields.next()? == "1";
        let failsafe = fields.next()? == "1";
        let builtin = fields.next()? == "1";
        let curve = Curve::parse(Some(curve)).ok()?;
        curve.validate().ok()?;
        Some(Self {
            pid,
            revision,
            state,
            temp,
            left,
            rejected,
            failsafe,
            builtin,
            folder: folder.to_owned(),
            prefs: Settings::parse(prefs).ok()?,
            curve,
        })
    }
    pub fn read() -> Option<Self> {
        let mut bytes = [0; SIZE];
        if !Channel::open(false)?.transfer(&mut bytes, false) {
            return None;
        }
        Self::parse(std::str::from_utf8(bytes.split(|b| *b == 0).next()?).ok()?)
    }
    pub fn profile(&self) -> &str {
        if self.builtin {
            "Built-in"
        } else {
            self.curve.profile()
        }
    }
    pub fn same_folder(&self) -> bool {
        std::env::current_dir()
            .is_ok_and(|p| p.to_string_lossy().to_lowercase() == self.folder.to_lowercase())
    }
    pub fn timer(&self) -> String {
        let direction = if self.temp.is_some_and(|t| self.curve.lookup(t) > self.state) {
            "Step up"
        } else {
            "Step down"
        };
        format!("{direction}  ·  {}s remaining", self.left)
    }
    pub fn thresholds(&self) -> String {
        let up = (0..=crate::curve::HARD_MAX).find(|&t| self.curve.lookup(t) > self.state);
        let down = (1..=crate::curve::HARD_MAX)
            .rev()
            .find(|&t| self.curve.target(t, Some(self.state)) < self.state);
        let up = up.map_or("—".into(), |t| {
            format!("{t}°C → {}", self.curve.lookup(t))
        });
        let down = down.map_or("—".into(), |t| {
            format!("<{}°C → {}", t + 1, self.curve.target(t, Some(self.state)))
        });
        format!("Rise {up}    Drop {down}")
    }
}

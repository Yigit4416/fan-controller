//! Read-only local HWiNFO SM2 snapshots. Offsets follow the packed hwisenssm2.h
//! layout. Record sizes come from the header because newer releases append fields.
use std::{
    ffi::c_void,
    time::{SystemTime, UNIX_EPOCH},
};
type Handle = *mut c_void;
#[link(name = "kernel32")]
extern "system" {
    fn OpenFileMappingA(access: u32, inherit: i32, name: *const u8) -> Handle;
    fn MapViewOfFile(handle: Handle, access: u32, high: u32, low: u32, size: usize) -> *const u8;
    fn UnmapViewOfFile(address: *const u8) -> i32;
    fn CloseHandle(handle: Handle) -> i32;
    fn OpenMutexA(access: u32, inherit: i32, name: *const u8) -> Handle;
    fn WaitForSingleObject(handle: Handle, timeout: u32) -> u32;
    fn ReleaseMutex(handle: Handle) -> i32;
}
const READ: u32 = 4;
const HEADER: usize = 44;
struct Mapping(Handle);
impl Drop for Mapping {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}
impl Mapping {
    fn copy(&self, size: usize) -> Option<Vec<u8>> {
        // Map exactly the validated byte count. Windows rejects oversize views.
        // Copy into owned storage before unmapping, never borrow shared memory.
        unsafe {
            let p = MapViewOfFile(self.0, READ, 0, 0, size);
            if p.is_null() {
                return None;
            }
            let mut bytes = vec![0; size];
            std::ptr::copy_nonoverlapping(p, bytes.as_mut_ptr(), size);
            UnmapViewOfFile(p);
            Some(bytes)
        }
    }
}
#[derive(Default, Debug, Clone, Copy)]
pub struct Temps {
    pub igpu: Option<f64>,
    pub cpu: Option<f64>,
    pub gpu: Option<f64>,
}
pub fn format_temp(t: Option<f64>) -> String {
    t.map_or("unavailable".into(), |n| format!("{n:.1}°C"))
}
impl Temps {
    pub fn values(self) -> [Option<u8>; 2] {
        [self.cpu, self.gpu].map(|v| v.map(|n| n.ceil() as u8))
    }
}
fn word(b: &[u8], i: usize) -> usize {
    u32::from_le_bytes(b[i..i + 4].try_into().unwrap()) as usize
}
fn layout(b: &[u8]) -> Option<(usize, usize, usize)> {
    if b.len() < HEADER || &b[..4] != b"HWiS" {
        return None;
    }
    let (offset, stride, count) = (word(b, 32), word(b, 36), word(b, 40));
    let end = offset.checked_add(stride.checked_mul(count)?)?;
    (offset >= HEADER && stride >= 316 && end <= 16 * 1024 * 1024).then_some((offset, stride, end))
}
fn decode(b: &[u8], now: u64) -> Option<Temps> {
    let (offset, stride, end) = layout(b)?;
    let poll = u64::from_le_bytes(b[12..20].try_into().ok()?);
    if now.abs_diff(poll) > 6 {
        return None;
    }
    let mut out = Temps::default();
    for row in b.get(offset..end)?.chunks_exact(stride) {
        if word(row, 0) != 1 {
            continue;
        }
        let name = row[12..140].split(|c| *c == 0).next()?;
        let unit = row[268..284].split(|c| *c == 0).next()?;
        if !unit.ends_with(b"C") {
            continue;
        }
        let v = f64::from_le_bytes(row[284..292].try_into().ok()?);
        if !(1.0..120.0).contains(&v) {
            continue;
        }
        let dest = match name {
            b"CPU (Tctl/Tdie)" => &mut out.cpu,
            b"GPU Temperature" => {
                let index = word(row, 4);
                let stride = word(b, 24);
                if index >= word(b, 28) || stride < 136 {
                    continue;
                }
                let group = word(b, 20).checked_add(index.checked_mul(stride)?)?;
                let label = b.get(group..group.checked_add(136)?)?.get(8..)?;
                if label.starts_with(b"iGPU ") {
                    &mut out.igpu
                } else if label.starts_with(b"dGPU ") || label.starts_with(b"GPU ") {
                    &mut out.gpu
                } else {
                    continue;
                }
            }
            _ => continue,
        };
        *dest = Some(dest.unwrap_or(v).max(v));
    }
    Some(out)
}
pub fn read() -> Option<Temps> {
    let map =
        Mapping(unsafe { OpenFileMappingA(READ, 0, c"Global\\HWiNFO_SENS_SM2".as_ptr().cast()) });
    if map.0.is_null() {
        return None;
    }
    let lock =
        Mapping(unsafe { OpenMutexA(0x100001, 0, c"Global\\HWiNFO_SM2_MUTEX".as_ptr().cast()) });
    if !lock.0.is_null() && !matches!(unsafe { WaitForSingleObject(lock.0, 100) }, 0 | 128) {
        return None;
    }
    let bytes = map
        .copy(HEADER)
        .and_then(|h| layout(&h))
        .and_then(|(_, _, size)| map.copy(size));
    if !lock.0.is_null() {
        unsafe {
            ReleaseMutex(lock.0);
        }
    }
    decode(
        &bytes?,
        SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn packed_snapshot() {
        let mut data = vec![0; HEADER + 460];
        data[..4].copy_from_slice(b"HWiS");
        for (i, n) in [(12, 100u32), (32, 44), (36, 460), (40, 1), (44, 1)] {
            data[i..i + 4].copy_from_slice(&n.to_le_bytes());
        }
        let label = b"CPU (Tctl/Tdie)";
        data[56..56 + label.len()].copy_from_slice(label);
        data[312..314].copy_from_slice(b"\xb0C");
        data[328..336].copy_from_slice(&83.8f64.to_le_bytes());
        assert_eq!(decode(&data, 101).unwrap().values(), [Some(84), None]);
        assert!(decode(&data, 107).is_none());
        assert!(decode(&data[..300], 100).is_none());
        data[56] = b'X';
        assert_eq!(decode(&data, 100).unwrap().cpu, None);
    }
}

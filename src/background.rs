//! A named Windows event acts as an exclusive writer lease. Its last handle
//! closes on process exit, even after a crash. No PID files or task scheduler.
use std::{
    io,
    os::windows::ffi::OsStrExt,
    thread,
    time::{Duration, Instant},
};

use winapi::um::{
    errhandlingapi::GetLastError,
    handleapi::CloseHandle,
    processthreadsapi::{CreateProcessW, PROCESS_INFORMATION, STARTUPINFOW},
    synchapi::{CreateEventW, OpenEventW, SetEvent, WaitForSingleObject},
    winnt::HANDLE as Handle,
};

pub const NO_WINDOW: u32 = 0x08000000;
const SYNC: u32 = 0x100000;
const SIGNAL: u32 = 2;
const WRITER: &str = "writer";
const STOP: &str = "stop";
const UNCHANGED: &str = "no-fan-writes";
const PROFILE: &str = "profile-confirmed";
const RESTORED: &str = "restored";
const STATES: [&str; 5] = ["state0", "state1", "state2", "state3", "failsafe"];

pub struct Event(Handle);
impl Drop for Event {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
fn name(key: &str) -> Vec<u16> {
    #[cfg(test)]
    let prefix = format!(
        "Local\\fanctl-test-{}",
        std::env::var("FANCTL_TEST_PARENT").unwrap_or_else(|_| std::process::id().to_string())
    );
    #[cfg(not(test))]
    let prefix = "Global\\fanctl-g15-v1";
    format!("{prefix}-{key}")
        .encode_utf16()
        .chain([0])
        .collect()
}
impl Event {
    fn create(key: &str) -> Result<Self, String> {
        Self::new(key, 1)
    }
    fn new(key: &str, manual: i32) -> Result<Self, String> {
        let name = name(key);
        let h = unsafe { CreateEventW(std::ptr::null_mut(), manual, 0, name.as_ptr()) };
        let code = unsafe { GetLastError() };
        if h.is_null() {
            return Err(io::Error::from_raw_os_error(code as i32).to_string());
        }
        let event = Self(h);
        if code == 183 {
            return Err(format!("fanctl {key} already in use"));
        }
        Ok(event)
    }
    fn open(key: &str, access: u32) -> Result<Option<Self>, String> {
        let h = unsafe { OpenEventW(access, 0, name(key).as_ptr()) };
        if !h.is_null() {
            return Ok(Some(Self(h)));
        }
        let e = io::Error::last_os_error();
        if e.kind() == io::ErrorKind::NotFound {
            Ok(None)
        } else {
            Err(e.to_string())
        }
    }
    fn signal(&self) -> Result<(), String> {
        if unsafe { SetEvent(self.0) } == 0 {
            return Err(io::Error::last_os_error().to_string());
        }
        Ok(())
    }
    fn wait(&self, ms: u32) -> bool {
        unsafe { WaitForSingleObject(self.0, ms) == 0 }
    }
}

pub fn writer() -> Result<Event, String> {
    Event::create(WRITER).map_err(|e|format!("Cannot take fan control ({e}). Check fanctl curve-status before using set, raw or run."))
}

fn reload_key() -> Result<String, String> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hash = DefaultHasher::new();
    std::env::current_dir()
        .map_err(|e| e.to_string())?
        .to_string_lossy()
        .to_lowercase()
        .hash(&mut hash);
    Ok(format!("reload-{}", hash.finish()))
}
pub fn reload() -> Result<bool, String> {
    let Some(event) = Event::open(&reload_key()?, SIGNAL)? else {
        return Ok(false);
    };
    event.signal()?;
    Ok(true)
}
pub struct Worker {
    reload: Event,
    stop: Event,
    restored: Event,
    profile: Event,
    unchanged: Event,
    state: Option<(usize, Event)>,
    _lease: Event,
}
impl Worker {
    pub fn acquire() -> Result<Self, String> {
        let lease = writer()?;
        let restored = Event::create(RESTORED)?;
        let profile = Event::create(PROFILE)?;
        let unchanged = Event::create(UNCHANGED)?;
        let stop = Event::create(STOP)?;
        let reload = Event::new(&reload_key()?, 0)?;
        Ok(Self {
            reload,
            stop,
            restored,
            profile,
            unchanged,
            state: None,
            _lease: lease,
        })
    }
    pub fn changed(&self) -> bool {
        self.reload.wait(0)
    }
    pub fn stopping(&self) -> bool {
        self.stop.wait(0)
    }
    pub fn unchanged(&self) -> Result<(), String> {
        self.unchanged.signal()?;
        self.restored.signal()
    }
    pub fn restored(&self, profile: bool) -> Result<(), String> {
        if profile {
            self.profile.signal()?;
        }
        self.restored.signal()
    }
    pub fn publish(&mut self, state: u8, missing: bool) {
        let i = if missing { 4 } else { state as usize };
        if self.state.as_ref().is_some_and(|(n, _)| *n == i) {
            return;
        }
        self.state = Event::create(STATES[i]).ok().map(|event| (i, event));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Off,
    Starting,
    Running(u8),
    Failsafe,
    Other,
    Stopping,
}
impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Curve off",
            Self::Starting => "Starting AWCC",
            Self::Running(n) => ["State 0", "State 1", "State 2", "State 3"][n as usize],
            Self::Failsafe => "Failsafe / 3",
            Self::Other => "Other writer",
            Self::Stopping => "Stopping",
        }
    }
}
pub fn status() -> Result<Status, String> {
    let Some(stop) = Event::open(STOP, SYNC)? else {
        return Ok(if Event::open(WRITER, SYNC)?.is_some() {
            Status::Other
        } else {
            Status::Off
        });
    };
    if stop.wait(0) {
        return Ok(Status::Stopping);
    }
    for (i, key) in STATES.iter().enumerate() {
        if Event::open(key, SYNC)?.is_some() {
            return Ok(if i == 4 {
                Status::Failsafe
            } else {
                Status::Running(i as u8)
            });
        }
    }
    Ok(Status::Starting)
}

pub fn stop() -> Result<&'static str, String> {
    let Some(stop) = Event::open(STOP, SIGNAL)? else {
        return match status()? {
            Status::Off => Ok("Controller already off. No profile change requested."),
            _ => Err("No background controller. Use Ctrl+C in any foreground run.".into()),
        };
    };
    let ack =
        Event::open(RESTORED, SYNC)?.ok_or("Worker stopped before restore could be confirmed")?;
    let profile = Event::open(PROFILE, SYNC)?;
    let unchanged = Event::open(UNCHANGED, SYNC)?;
    stop.signal()?;
    if !ack.wait(35000) {
        return Err("Restore unconfirmed. Check fanctl curve-status and verify fan RPM.".into());
    }
    let confirmed = profile.as_ref().is_some_and(|p| p.wait(0));
    let untouched = unchanged.as_ref().is_some_and(|p| p.wait(0));
    drop(unchanged);
    drop(profile);
    drop(stop);
    drop(ack);
    let deadline = Instant::now() + Duration::from_secs(2);
    while status()? != Status::Off {
        if Instant::now() >= deadline {
            return Err("Restore acknowledged but a fan writer is still present.".into());
        }
        thread::sleep(Duration::from_millis(50));
    }
    if untouched {
        Ok("Stopped before the first fan command. Firmware unchanged.")
    } else if confirmed {
        Ok("Curve stopped. Dell profile reapplied and read back. Verify fan RPM in monitor mode.")
    } else {
        Err("Curve stopped at fixed state 2. Dell profile unconfirmed. Check RPM and select a Dell thermal profile.".into())
    }
}

// Suppress console attachment and disable handle inheritance altogether.
// Redirecting stdio alone can keep the launching shell's pipes open.
struct Process(Handle);
impl Drop for Process {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
fn spawn_worker() -> Result<Process, String> {
    use std::ptr::null_mut;
    let path = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    #[cfg(test)]
    let args = "fanctl --exact background::tests::mock_worker";
    #[cfg(not(test))]
    let args = "fanctl __curve-worker";
    let mut cmd: Vec<u16> = args.encode_utf16().chain([0]).collect();
    // Both structures contain only integer fields and nullable pointers.
    unsafe {
        let mut startup: STARTUPINFOW = std::mem::zeroed();
        startup.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
        let mut info: PROCESS_INFORMATION = std::mem::zeroed();
        if CreateProcessW(
            exe.as_ptr(),
            cmd.as_mut_ptr(),
            null_mut(),
            null_mut(),
            0,
            NO_WINDOW,
            null_mut(),
            std::ptr::null(),
            &mut startup,
            &mut info,
        ) == 0
        {
            return Err(io::Error::last_os_error().to_string());
        }
        CloseHandle(info.hThread);
        Ok(Process(info.hProcess))
    }
}

pub fn launch() -> Result<(), String> {
    match status()? {
        Status::Off => {}
        Status::Running(_) | Status::Starting | Status::Failsafe => return Ok(()),
        _ => return Err("Fan control busy. Check fanctl curve-status.".into()),
    }
    // Fail early on invalid inputs, before creating a child.
    crate::controller::configuration()?;
    let child = spawn_worker()?;
    let deadline = Instant::now() + Duration::from_secs(18);
    loop {
        if matches!(status()?, Status::Running(_) | Status::Failsafe) {
            return Ok(());
        }
        if unsafe { WaitForSingleObject(child.0, 0) } == 0 {
            return Err("Curve failed to start. Check elevation and fanctl awcc.".into());
        }
        if Instant::now() >= deadline {
            return Err("Start still pending. Check fanctl curve-status.".into());
        }
        thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(test)]
fn test_group() -> String {
    std::env::var("FANCTL_TEST_PARENT").unwrap_or_else(|_| std::process::id().to_string())
}

#[cfg(test)]
fn mock_log() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("fanctl-simulated-writes-{}.txt", test_group()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    #[test]
    fn mock_reload() {
        if std::env::var_os("FANCTL_TEST_PARENT").is_some() {
            assert_eq!(reload(), Ok(true));
        }
    }
    #[test]
    fn mock_launcher() {
        if std::env::var_os("FANCTL_TEST_PARENT").is_some() {
            launch().unwrap();
        }
    }
    #[test]
    fn mock_worker() {
        if std::env::var_os("FANCTL_TEST_PARENT").is_none() {
            return;
        }
        // Bound the child even if its parent test is interrupted.
        thread::spawn(|| {
            thread::sleep(Duration::from_secs(30));
            std::process::exit(2);
        });
        crate::controller::worker().unwrap();
    }
    #[test]
    fn ownership_and_restore_handshake() {
        let mut w = Worker::acquire().unwrap();
        assert!(writer().is_err());
        assert_eq!(reload(), Ok(true));
        assert!(w.changed());
        assert!(!w.changed());
        assert_eq!(status(), Ok(Status::Starting));
        w.publish(1, false);
        assert_eq!(status(), Ok(Status::Running(1)));
        w.publish(3, true);
        assert_eq!(status(), Ok(Status::Failsafe));
        let client = thread::spawn(stop);
        assert!(w.stop.wait(2000));
        assert_eq!(status(), Ok(Status::Stopping));
        w.restored(false).unwrap();
        drop(w);
        assert!(client
            .join()
            .unwrap()
            .unwrap_err()
            .contains("fixed state 2"));
        assert_eq!(status(), Ok(Status::Off));
        assert!(writer().is_ok());
        let log = mock_log();
        std::fs::write(&log, "").unwrap();
        // The launcher starts a simulated worker and then exits completely.
        // Reopening the dashboard must reuse the surviving grandchild.
        let dir = std::env::temp_dir().join(format!("fanctl-fixture-{}", test_group()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("fanctl.curve"), "0 0\n50 1\n70 2\n80 3").unwrap();
        let result = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "background::tests::mock_launcher"])
            .env("FANCTL_TEST_PARENT", test_group())
            .env("FANCTL_TEST_LOG", &log)
            .current_dir(&dir)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stdout)
        );
        assert_eq!(status().unwrap(), Status::Running(1));
        let active = crate::live::Snapshot::read().unwrap();
        assert_eq!(active.temp, Some(62));
        assert_eq!(active.mean, Some(62));
        assert_eq!(active.prefs.average, 60);
        assert_eq!(active.revision, 0);
        assert_eq!(active.curve.points[1].temp, 50);
        assert!(!active.same_folder());
        launch().unwrap();
        std::fs::write(dir.join("fanctl.curve"), "0 1\n55 3").unwrap();
        std::fs::write(dir.join("fanctl.settings"), "average_seconds=25").unwrap();
        let result = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "background::tests::mock_reload"])
            .env("FANCTL_TEST_PARENT", test_group())
            .current_dir(&dir)
            .output()
            .unwrap();
        assert!(result.status.success());
        let deadline = Instant::now() + Duration::from_secs(6);
        while status().unwrap() != Status::Running(3) {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(50));
        }
        assert!(writer().is_err());
        let active = crate::live::Snapshot::read().unwrap();
        assert_eq!(active.revision, 1);
        assert_eq!(active.prefs.average, 25);
        assert_eq!(active.curve.points[1].temp, 55);
        assert!(!active.rejected);
        assert!(stop().unwrap().contains("profile reapplied"));
        let writes = std::fs::read_to_string(&log).unwrap();
        assert_eq!(writes, "0=1 1=1 0=3 1=3 ");
        std::fs::remove_file(dir.join("fanctl.curve")).unwrap();
        std::fs::remove_file(dir.join("fanctl.settings")).unwrap();
        // Windows retains the current directory until process teardown,
        // briefly after the restoration acknowledgment.
        let deadline = Instant::now() + Duration::from_secs(4);
        while let Err(e) = std::fs::remove_dir(&dir) {
            assert!(
                e.raw_os_error() == Some(32) && Instant::now() < deadline,
                "{e}"
            );
            thread::sleep(Duration::from_millis(50));
        }
        std::fs::remove_file(log).unwrap();
    }
}

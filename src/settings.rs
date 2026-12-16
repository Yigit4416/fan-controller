use std::{
    fs,
    io::{self, Write},
    path::Path,
    time::Duration,
};

pub const PATH: &str = "fanctl.settings";
pub const INTERVALS: [u64; 4] = [1, 2, 3, 5];
pub const MAX_RISE: u64 = 10;
pub const MAX_COOLDOWN: u64 = 120;
pub const MAX_AVERAGE: u64 = 120;
pub const WINDOWS: [usize; 3] = [16, 31, 61];
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub monitor: u64,
    pub control: u64,
    pub rise: u64,
    pub cooldown: u64,
    pub average: u64,
    pub window: usize,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            monitor: 2,
            control: 2,
            window: 31,
            rise: 2,
            cooldown: 6,
            average: 60,
        }
    }
}
impl Settings {
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut s = Self::default();
        for line in text.lines().filter(|l| !l.trim().is_empty()) {
            let invalid = || format!("Invalid setting: {line}");
            let (key, value) = line.split_once('=').ok_or_else(invalid)?;
            let n = value.trim().parse::<u64>().map_err(|_| invalid())?;
            match key.trim() {
                "monitor_seconds" if INTERVALS.contains(&n) => s.monitor = n,
                "control_seconds" if (1..=2).contains(&n) => s.control = n,
                "rise_seconds" if n <= MAX_RISE => s.rise = n,
                "cooldown_seconds" if n <= MAX_COOLDOWN => s.cooldown = n,
                "average_seconds" if n <= MAX_AVERAGE => s.average = n,
                "history_samples" if WINDOWS.contains(&(n as usize)) => s.window = n as usize,
                _ => return Err(invalid()),
            }
        }
        Ok(s)
    }
    pub fn encode(self) -> String {
        format!(
            "monitor_seconds={}\ncontrol_seconds={}\nhistory_samples={}\ncooldown_seconds={}\nrise_seconds={}\naverage_seconds={}\n",
            self.monitor, self.control, self.window, self.cooldown,self.rise,self.average
        )
    }
    pub fn interval(self) -> Duration {
        Duration::from_secs(self.monitor)
    }
    pub fn adjust(&mut self, row: usize, delta: isize) {
        fn cycle<T: PartialEq + Copy>(value: &mut T, values: &[T], delta: isize) {
            let i = values.iter().position(|x| x == value).unwrap();
            *value = values[(i as isize + delta).rem_euclid(values.len() as isize) as usize];
        }
        match row {
            0 => cycle(&mut self.monitor, &INTERVALS, delta),
            1 => cycle(&mut self.window, &WINDOWS, delta),
            2 => cycle(&mut self.control, &[1, 2], delta),
            3 => {
                self.cooldown = self
                    .cooldown
                    .saturating_add_signed(delta as i64)
                    .min(MAX_COOLDOWN)
            }
            4 => self.rise = self.rise.saturating_add_signed(delta as i64).min(MAX_RISE),
            5 => {
                self.average = self
                    .average
                    .saturating_add_signed(delta as i64)
                    .min(MAX_AVERAGE)
            }
            _ => {}
        }
    }
}
pub fn read(path: &str) -> Result<Option<String>, String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{path}: {e}")),
    }
}
// Write beside the destination so a failed write cannot truncate the current file.
pub fn save(path: &str, original: &Option<String>, text: &str) -> Result<(), String> {
    if &read(path)? != original {
        return Err("File changed on disk. Reload before saving.".into());
    }
    let tmp = format!("{path}.{}.tmp", std::process::id());
    let mut file = fs::File::create_new(&tmp).map_err(|e| e.to_string())?;
    let result = (|| -> io::Result<()> {
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(Path::new(&tmp), path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result.map_err(|e| e.to_string())
}

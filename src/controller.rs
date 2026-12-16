use crate::{
    awcc::Monitor,
    background::Worker,
    curve::{self, Cooling, Curve},
    hwinfo,
    settings::{self, Settings},
    smm::{valid, Smm},
};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::thread;
use std::time::{Duration, Instant};
pub const DEFAULT_RESTORE: u8 = 2; // state applied on exit (the one you tested)

static STOP: AtomicBool = AtomicBool::new(false);
static DONE: AtomicBool = AtomicBool::new(false);

extern "system" {
    fn SetConsoleCtrlHandler(h: Option<unsafe extern "system" fn(u32) -> i32>, add: i32) -> i32;
}
unsafe extern "system" fn on_ctrl(_: u32) -> i32 {
    STOP.store(true, SeqCst);
    // give main up to 4 s to restore the fans (window-close events kill us shortly after)
    let t = Instant::now();
    while !DONE.load(SeqCst) && t.elapsed() < Duration::from_secs(4) {
        thread::sleep(Duration::from_millis(50));
    }
    1
}

pub fn configuration() -> Result<(Curve, Settings), String> {
    let (curve, _) = curve::load_curve(curve::DEFAULT_PATH)?;
    let settings = Settings::parse(&settings::read(settings::PATH)?.unwrap_or_default())?;
    Ok((curve, settings))
}

fn awcc_temperature(sensors: &[(u8, u8, u8)], extra: hwinfo::Temps) -> Option<u8> {
    let read = |id, kind| {
        sensors
            .iter()
            .find(|&&(i, k, t)| i == id && k == kind && valid(t))
            .map(|s| s.2)
    };
    let dell = read(1, 1)?.max(read(6, 2)?);
    Some(
        extra
            .values()
            .into_iter()
            .flatten()
            .fold(dell, u8::max)
            .max(extra.igpu.unwrap_or_default().ceil() as u8),
    )
}

enum Input {
    Awcc(Option<Monitor>),
    Legacy(Vec<u8>),
}
impl Input {
    fn read(&mut self, s: &mut Smm) -> Option<u8> {
        match self {
            Self::Awcc(slot) => {
                if slot.is_none() {
                    *slot = Monitor::open();
                }
                let Some(frame) = slot.as_mut()?.sample() else {
                    *slot = None;
                    return None;
                };
                #[cfg(not(test))]
                let extra = hwinfo::read().unwrap_or_default();
                #[cfg(test)]
                let extra = hwinfo::Temps::default();
                awcc_temperature(&frame.sensors, extra)
            }
            Self::Legacy(ids) => ids
                .iter()
                .map(|&id| s.temp(id).ok().filter(|&t| valid(t)))
                .collect::<Option<Vec<_>>>()?
                .into_iter()
                .max(),
        }
    }
}

fn stopping(worker: Option<&Worker>) -> bool {
    STOP.load(SeqCst) || worker.is_some_and(Worker::stopping)
}

#[derive(Default)]
struct RollingMean(std::collections::VecDeque<(Instant, u8)>);

impl RollingMean {
    // Use elapsed time, so slow WMI calls never stretch the window.
    fn sample(&mut self, now: Instant, temp: Option<u8>, seconds: u64) -> Option<u8> {
        if seconds == 0 || temp.is_none() {
            self.0.clear();
            return temp;
        }
        let window = Duration::from_secs(seconds);
        while self
            .0
            .front()
            .is_some_and(|(at, _)| now.duration_since(*at) >= window)
        {
            self.0.pop_front();
        }
        self.0.push_back((now, temp?));
        let total: usize = self.0.iter().map(|&(_, t)| usize::from(t)).sum();
        Some(total.div_ceil(self.0.len()) as u8)
    }
}

fn run(
    s: &mut Smm,
    mut input: Input,
    mut curve: Curve,
    mut settings: Settings,
    mut worker: Option<&mut Worker>,
    armed: &mut bool,
) -> Result<(), String> {
    let channel = worker
        .as_ref()
        .and_then(|_| crate::live::Channel::open(true));
    let folder = std::env::current_dir()
        .map_err(|e| e.to_string())?
        .to_string_lossy()
        .into_owned();
    let mut revision = 0;
    let mut rejected = false;
    let mut builtin = !std::path::Path::new(curve::DEFAULT_PATH).exists();
    let mut cooling = Cooling::default();
    let mut history = RollingMean::default();
    let mut cur = None;
    let mut missing = false;
    let mut asserted = Instant::now();
    while !stopping(worker.as_deref()) {
        let tick = Instant::now();
        if worker.as_ref().is_some_and(|w| w.changed()) {
            revision += 1;
            if let Ok((next, prefs)) = configuration() {
                rejected = false;
                builtin = !std::path::Path::new(curve::DEFAULT_PATH).exists();
                if settings.average != prefs.average || settings.control != prefs.control {
                    history = RollingMean::default();
                    cooling = Cooling::default();
                }
                if curve.points != next.points
                    || settings.cooldown != prefs.cooldown
                    || settings.rise != prefs.rise
                {
                    cooling = Cooling::default();
                }
                curve = next;
                settings = prefs;
            } else {
                rejected = true;
            }
        }
        let temp = input.read(s);
        if stopping(worker.as_deref()) {
            break;
        }
        if temp.is_none() && cur.is_none() {
            return Err(
                "AWCC CPU/GPU pair unavailable. Check fanctl awcc and administrator access.".into(),
            );
        }
        let now = Instant::now();
        let mean = history.sample(now, temp, settings.average);
        let input_temp = curve.control_input(temp, mean, cur);
        let want = cooling.next(&curve, input_temp, cur, now, settings);
        if cur != Some(want)
            || missing != temp.is_none()
            || asserted.elapsed() >= Duration::from_secs(30)
        {
            if worker.is_none() {
                println!("Live {temp:?} | curve input {input_temp:?} -> state {want}");
            }
            // If a write fails, retry using a new child at the protective state.
            *armed = true;
            if s.set_state(want).is_err() {
                *s = Smm::new()?;
                s.set_state(3)?;
                cooling = Cooling::default();
                cur = Some(3);
                missing = true;
            } else {
                cur = Some(want);
                missing = temp.is_none();
            }
            asserted = Instant::now();
            if let Some(w) = worker.as_mut() {
                w.publish(cur.unwrap(), missing);
            }
        }
        if let Some(channel) = &channel {
            channel.send(&crate::live::Snapshot {
                pid: std::process::id(),
                revision,
                folder: folder.clone(),
                curve: curve.clone(),
                prefs: settings,
                state: cur.unwrap(),
                temp,
                mean,
                left: cooling.remaining(settings),
                rejected,
                failsafe: missing,
                builtin,
            });
        }
        let period = Duration::from_secs(settings.control);
        while !stopping(worker.as_deref()) && tick.elapsed() < period {
            thread::sleep(
                period
                    .saturating_sub(tick.elapsed())
                    .min(Duration::from_millis(100)),
            );
        }
    }
    Ok(())
}

fn drive(
    s: &mut Smm,
    curve: Curve,
    prefs: Settings,
    restore: Option<u8>,
    smm_only: bool,
    mut worker: Option<Worker>,
) -> Result<(), String> {
    let mut input = if smm_only {
        let ids: Vec<_> = s
            .sensors()
            .into_iter()
            .filter(|&(_, k, t)| matches!(k, 1 | 2) && valid(t))
            .map(|r| r.0)
            .collect();
        if ids.is_empty() {
            return Err("No usable Dell SMM sensor.".into());
        }
        Input::Legacy(ids)
    } else {
        Input::Awcc(None)
    };
    // Preflight before arming restoration. Neither a missing sensor nor a failed
    // permissions check at startup should cause a fan write.
    if input.read(s).is_none() {
        return Err(
            "Missing CPU/GPU readings. Check fanctl awcc and elevation. Fans unchanged.".into(),
        );
    }
    s.rpm(0)?;
    s.rpm(1)?;
    if worker.is_none() {
        if unsafe { SetConsoleCtrlHandler(Some(on_ctrl), 1) } == 0 {
            return Err("Could not install exit handler".into());
        }
        match restore {
            Some(state) => println!("Curve active. Ctrl+C requests state {state} and exits."),
            None => println!(
                "Curve active. Ctrl+C reapplies the Dell thermal profile (fallback state 2)."
            ),
        }
    }
    let mut armed = false;
    let r = catch_unwind(AssertUnwindSafe(|| {
        run(s, input, curve, prefs, worker.as_mut(), &mut armed)
    }))
    .unwrap_or_else(|_| Err("Controller panic".into()));
    // A cancelled startup or lost second reading must never initiate a write.
    if !armed {
        DONE.store(true, SeqCst);
        if let Some(w) = worker {
            w.unchanged()?;
        }
        return r;
    }
    let profile = if restore.is_none() {
        crate::awcc::handoff()
    } else {
        None
    };
    if profile.is_none() {
        let state = restore.unwrap_or(DEFAULT_RESTORE);
        let back = s.set_state(state).or_else(|_| Smm::new()?.set_state(state));
        DONE.store(true, SeqCst);
        back.map_err(|e| format!("Failed to restore state {state}: {e}"))?;
        if restore.is_none() {
            eprintln!("Dell profile unconfirmed. Fallback to fixed state {state}.");
        } else {
            println!("Requested restore state {state}.");
        }
    } else if let Some(id) = profile {
        DONE.store(true, SeqCst);
        println!("Dell profile {id} reapplied and read back. Verify RPM in monitor mode.");
    }
    if let Some(w) = worker {
        w.restored(profile.is_some())?;
    }
    r
}

pub fn worker() -> Result<(), String> {
    let worker = Worker::acquire()?;
    let (curve, prefs) = configuration()?;
    drive(&mut Smm::new()?, curve, prefs, None, false, Some(worker))
}

pub fn start(
    s: &mut Smm,
    curve: &Curve,
    restore: Option<u8>,
    smm_only: bool,
) -> Result<(), String> {
    let prefs = Settings::parse(&settings::read(settings::PATH)?.unwrap_or_default())?;
    drive(s, curve.clone(), prefs, restore, smm_only, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mean_expires_by_time_and_resets_on_loss_or_disable() {
        let mut history = RollingMean::default();
        let start = Instant::now();
        let mut poll = |s, t, window| history.sample(start + Duration::from_secs(s), t, window);
        assert_eq!(poll(0, Some(50), 60), Some(50));
        assert_eq!(poll(59, Some(71), 60), Some(61));
        assert_eq!(poll(60, Some(75), 60), Some(73));
        assert_eq!(poll(61, None, 60), None);
        assert_eq!(poll(62, Some(42), 60), Some(42));
        assert_eq!(poll(63, Some(78), 0), Some(78));
        assert_eq!(poll(64, Some(51), 60), Some(51));
        assert_eq!(poll(150, Some(67), 60), Some(67));
    }

    #[test]
    fn minute_mean_smooths_brief_spikes_but_preserves_top_state() {
        let mut history = RollingMean::default();
        let curve = Curve::parse(None).unwrap();
        let start = Instant::now();
        let mut cooling = Cooling::default();
        let mut state = None;
        let mut poll = |s, t| {
            let now = start + Duration::from_secs(s);
            let mean = history.sample(now, t, 60);
            let input = curve.control_input(t, mean, state);
            let next = cooling.next(&curve, input, state, now, Settings::default());
            state = Some(next);
            next
        };
        for second in 0..60 {
            assert_eq!(poll(second, Some(60)), 1);
        }
        for second in 60..65 {
            assert_eq!(poll(second, Some(78)), 1);
        }
        for second in 65..125 {
            poll(second, Some(73));
        }
        assert_eq!(poll(125, Some(73)), 2);
        assert_eq!(poll(126, Some(80)), 3);
        for second in 127..135 {
            assert_eq!(poll(second, Some(75)), 3);
        }
        assert_eq!(poll(135, None), 3);
        let low = Curve::parse(Some("0 1\n70 2")).unwrap();
        assert_eq!(low.control_input(Some(95), Some(51), Some(1)), Some(95));
    }

    #[test]
    fn sensor_priority_and_loss() {
        let pair = [(1, 1, 51), (6, 2, 47)];
        assert_eq!(awcc_temperature(&pair, Default::default()), Some(51));
        let hw = hwinfo::Temps {
            cpu: Some(59.1),
            gpu: Some(46.6),
            igpu: None,
        };
        assert_eq!(awcc_temperature(&pair, hw), Some(60));
        assert_eq!(awcc_temperature(&[(1, 1, 51), (6, 2, 86)], hw), Some(86));
        assert_eq!(awcc_temperature(&pair[..1], hw), None);
        assert_eq!(awcc_temperature(&[(1, 1, 255), (6, 2, 44)], hw), None);
    }
}

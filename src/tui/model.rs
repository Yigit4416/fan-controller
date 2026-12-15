use super::editor::Editor;
use crate::{
    settings::{self, Settings},
    smm::{valid, Smm},
};
use std::collections::{BTreeMap, VecDeque};

pub const CAP: usize = 61;
#[derive(Default)]
pub struct Sample {
    pub awcc: bool,
    pub hw: crate::hwinfo::Temps,
    pub rpm: [Option<u16>; 2],
    pub nominal: [Option<u16>; 2],
    pub sensors: Vec<(u8, u8, u8)>,
}
impl Sample {
    pub fn hottest(&self, kind: u8) -> Option<u8> {
        if let Some(t) = self.hw.values()[(kind - 1) as usize] {
            return Some(t);
        }
        self.sensors
            .iter()
            .filter(|(_, k, t)| *k == kind && valid(*t))
            .map(|s| s.2)
            .max()
    }
}

pub fn demo(n: usize) -> Sample {
    let x = n as f64;
    let cpu = 62. + 9. * (x * 0.34).sin() + 4. * (x * 0.91).cos() + 2. * (x * 2.3).sin();
    let gpu = 49. + 6. * (x * 0.29).cos() + 3. * (x * 0.75).sin();
    Sample {
        awcc: false,
        hw: Default::default(),
        rpm: [Some((cpu * 44.) as u16), Some((gpu * 51.) as u16)],
        nominal: [Some(5200), Some(5400)],
        sensors: vec![(0, 1, cpu as u8), (1, 2, gpu as u8), (2, 3, 41), (3, 5, 32)],
    }
}
pub enum Source {
    Preview(usize),
    Dell(crate::awcc::Monitor),
    Live(Option<(Smm, [Option<u16>; 2])>),
}
impl Source {
    pub fn new(preview: bool) -> Self {
        if preview {
            Self::Preview(CAP)
        } else {
            crate::awcc::Monitor::open()
                .map(Self::Dell)
                .unwrap_or(Self::Live(None))
        }
    }
    pub fn read(&mut self) -> Result<Sample, String> {
        match self {
            Self::Preview(n) => {
                let s = demo(*n);
                *n += 1;
                Ok(s)
            }
            Self::Dell(monitor) => {
                if let Some(snapshot) = monitor.sample() {
                    return Ok(Sample {
                        awcc: true,
                        hw: crate::hwinfo::read().unwrap_or_default(),
                        sensors: snapshot.sensors,
                        rpm: snapshot.rpm,
                        nominal: snapshot.limits,
                    });
                }
                *self = Self::Live(None);
                self.read()
            }
            Self::Live(slot) => {
                if slot.is_none() {
                    let mut s = Smm::new()?;
                    let limits = [0, 1].map(|i| {
                        let [low, mid, high] = [1, 2, 3].map(|state| s.nominal(i, state).ok());
                        match (low, mid, high) {
                            (Some(a), Some(b), Some(c))
                                if a > 0 && a < b && b < c && c != u16::MAX =>
                            {
                                Some(c)
                            }
                            _ => None,
                        }
                    });
                    *slot = Some((s, limits));
                }
                let (s, limits) = slot.as_mut().unwrap();
                let [a, b] = [0, 1].map(|i| s.rpm(i));
                let sensors = s.sensors();
                let hw = crate::hwinfo::read().unwrap_or_default();
                if let (Err(e), Err(_)) = (&a, &b) {
                    if sensors.is_empty() && hw.cpu.is_none() && hw.gpu.is_none() {
                        *slot = None;
                        return Err(e.clone());
                    }
                }
                Ok(Sample {
                    awcc: false,
                    hw,
                    rpm: [a.ok(), b.ok()],
                    nominal: *limits,
                    sensors,
                })
            }
        }
    }
}
pub struct App {
    pub preview: bool,
    pub control: crate::background::Status,
    pub control_error: Option<String>,
    pub tab: usize,
    pub settings: Settings,
    pub original: Result<Option<String>, String>,
    pub setting: usize,
    pub status: String,
    pub editor: Editor,
    pub dialog: Option<super::actions::Dialog>,
    pub active: Option<crate::live::Snapshot>,
    pub pending: Option<super::actions::Pending>,
    pub notice: String,
    pub current: Sample,
    pub history: VecDeque<[Option<u8>; 2]>,
    pub extrema: BTreeMap<(u8, u8), (u8, u8)>,
    pub error: Option<String>,
}
impl App {
    pub fn new(preview: bool) -> Self {
        let original = settings::read(settings::PATH);
        let prefs = original
            .clone()
            .and_then(|s| Settings::parse(&s.unwrap_or_default()));
        let status = prefs.as_ref().err().cloned().unwrap_or_default();
        let mut app = Self {
            preview,
            control: crate::background::Status::Off,
            control_error: None,
            tab: 0,
            settings: prefs.unwrap_or_default(),
            original,
            setting: 0,
            status,
            editor: Editor::load(),
            dialog: None,
            active: None,
            pending: None,
            notice: String::new(),
            current: Sample::default(),
            history: VecDeque::new(),
            extrema: BTreeMap::new(),
            error: None,
        };
        if preview {
            for i in 0..CAP {
                app.update(Ok(demo(i)));
            }
        }
        app
    }
    pub fn update(&mut self, result: Result<Sample, String>) {
        self.error = result.as_ref().err().cloned();
        let next = result.unwrap_or_default();
        if self.current.awcc != next.awcc {
            self.extrema.clear();
            self.history.clear();
        }
        if self.current.hw.values().map(|v| v.is_some()) != next.hw.values().map(|v| v.is_some()) {
            self.history.clear();
        }
        self.current = next;
        for &(id, k, t) in &self.current.sensors {
            if valid(t) {
                let (lo, hi) = self.extrema.entry((id, k)).or_insert((t, t));
                *lo = (*lo).min(t);
                *hi = (*hi).max(t);
            }
        }
        if self.history.len() == CAP {
            self.history.pop_front();
        }
        self.history
            .push_back([1, 2].map(|k| self.current.hottest(k)));
    }
}

use crate::settings;
pub const DEFAULT_PATH: &str = "fanctl.curve";
pub const HARD_MAX: u8 = 95;
pub const HYST: u8 = 5;
const DEFAULT: &str = "0 0\n55 1\n70 2\n80 3\n";
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Point {
    pub temp: u8,
    pub state: u8,
    pub gap: u8,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Curve {
    pub points: Vec<Point>,
    pub comments: Vec<String>,
}
pub fn load_curve(path: &str) -> Result<(Curve, bool), String> {
    let raw = settings::read(path)?;
    let curve = Curve::parse(raw.as_deref())?;
    curve.validate()?;
    Ok((curve, raw.is_none()))
}
impl Curve {
    pub fn profile(&self) -> &str {
        self.comments
            .iter()
            .find_map(|s| s.strip_prefix("# preset: "))
            .unwrap_or(DEFAULT_PATH)
    }
    pub fn set_profile(&mut self, name: &str) {
        self.comments.retain(|s| !s.starts_with("# preset: "));
        if name != DEFAULT_PATH {
            self.comments.push(format!("# preset: {name}"));
        }
    }
    pub fn same_steps(&self, other: &Self) -> bool {
        self.profile() == other.profile() && self.points == other.points
    }
    pub fn summary(&self) -> String {
        self.points
            .iter()
            .map(|p| format!("{}°→{}", p.temp, p.state))
            .collect::<Vec<_>>()
            .join("  ")
    }

    pub fn parse(text: Option<&str>) -> Result<Self, String> {
        let mut points = vec![];
        let mut comments = vec![];
        for line in text.unwrap_or(DEFAULT).lines() {
            let (data, note) = line.split_once('#').unwrap_or((line, ""));
            if !note.is_empty() {
                comments.push(format!("#{note}"));
            }
            let cols: Vec<_> = data.split_whitespace().collect();
            if cols.is_empty() {
                continue;
            }
            let bad = || format!("Bad curve row: {line}");
            if !(2..=3).contains(&cols.len()) {
                return Err(bad());
            }
            let temp = cols[0].parse().map_err(|_| bad())?;
            let state = cols[1].parse().map_err(|_| bad())?;
            if state > 3 {
                return Err("State must be 0–3".into());
            }
            let gap = cols
                .get(2)
                .map(|v| v.parse())
                .transpose()
                .map_err(|_| bad())?
                .unwrap_or(HYST);
            points.push(Point { temp, state, gap });
        }
        if points.is_empty() {
            return Err("Curve file is empty".into());
        }
        points.sort_by_key(|p| p.temp);
        Ok(Self { points, comments })
    }
    pub fn validate(&self) -> Result<(), String> {
        for p in &self.points {
            if !(1..=10).contains(&p.gap) {
                return Err("Hysteresis must be 1–10°C".into());
            }
        }
        for pair in self.points.windows(2) {
            let [a, b] = pair else { unreachable!() };
            if b.temp <= a.temp {
                return Err("Thresholds must increase".into());
            }
            if b.state < a.state {
                return Err("Fan speed cannot fall as temperature rises".into());
            }
            if b.temp.saturating_sub(b.gap) < a.temp.saturating_sub(a.gap) {
                return Err("Cooling thresholds must stay in order".into());
            }
        }
        Ok(())
    }
    pub fn encode(&self) -> String {
        let mut out = String::new();
        for c in &self.comments {
            out.push_str(c);
            out.push('\n');
        }
        for p in &self.points {
            out.push_str(&format!("{:<4}{}", p.temp, p.state));
            if p.gap != HYST {
                out.push_str(&format!("   {}", p.gap));
            }
            out.push('\n');
        }
        out
    }
    /// Never smooth away a live top-state request or its hysteresis.
    pub fn control_input(
        &self,
        temp: Option<u8>,
        mean: Option<u8>,
        current: Option<u8>,
    ) -> Option<u8> {
        let live = temp?;
        let average = mean.unwrap_or(live);
        Some(if self.target(live, current) == 3 {
            live.max(average)
        } else {
            average
        })
    }
    pub fn lookup(&self, t: u8) -> u8 {
        if t >= HARD_MAX {
            return 3;
        }
        self.points
            .iter()
            .rev()
            .find(|p| p.temp <= t)
            .unwrap_or(&self.points[0])
            .state
    }
    pub fn target(&self, t: u8, current: Option<u8>) -> u8 {
        let up = self.lookup(t);
        let Some(c) = current else { return up };
        if up >= c {
            return up;
        }
        let hold = self
            .points
            .iter()
            .rev()
            .find(|p| t.saturating_add(p.gap) >= p.temp)
            .unwrap_or(&self.points[0])
            .state;
        hold.min(c)
    }
}
/// Downward moves need continuous cooling. Track the highest requested state
/// during the hold so a last-second dip cannot skip straight to fan-off.
#[derive(Default)]
pub struct Cooling {
    rising: Option<std::time::Instant>,
    since: Option<(std::time::Instant, u8)>,
}
impl Cooling {
    // Brief spikes may pass without a state change. Never wait at startup,
    // for missing sensors, top speed or the hard override.
    pub fn next(
        &mut self,
        curve: &Curve,
        temp: Option<u8>,
        current: Option<u8>,
        now: std::time::Instant,
        prefs: settings::Settings,
    ) -> u8 {
        if let (Some(t), Some(state)) = (temp, current) {
            let want = curve.lookup(t);
            if want > state && want < 3 && t < HARD_MAX && prefs.rise > 0 {
                self.since = None;
                let start = self.rising.get_or_insert(now);
                if now.duration_since(*start) < std::time::Duration::from_secs(prefs.rise) {
                    return state;
                }
            }
        }
        self.rising = None;
        self.target(
            curve,
            temp,
            current,
            now,
            std::time::Duration::from_secs(prefs.cooldown),
        )
    }

    pub fn remaining(&self, prefs: settings::Settings) -> u64 {
        if let Some(start) = self.rising {
            return prefs.rise.saturating_sub(start.elapsed().as_secs());
        }
        let seconds = prefs.cooldown;
        self.since.map_or(0, |(start, _)| {
            seconds.saturating_sub(start.elapsed().as_secs())
        })
    }

    pub fn target(
        &mut self,
        curve: &Curve,
        temp: Option<u8>,
        current: Option<u8>,
        now: std::time::Instant,
        delay: std::time::Duration,
    ) -> u8 {
        let want = temp.map_or(3, |t| curve.target(t, current));
        if current.is_none_or(|c| want >= c) || delay.is_zero() {
            self.since = None;
            return want;
        }
        let (start, high) = self.since.get_or_insert((now, want));
        *high = (*high).max(want);
        if now.duration_since(*start) < delay {
            return current.unwrap();
        }
        let next = *high;
        self.since = None;
        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_transitions() {
        let curve = Curve::parse(None).unwrap();
        for temp in 1..120u8 {
            for c in 0..=3 {
                let old = |t| match t {
                    0..=54 => 0,
                    55..=69 => 1,
                    70..=79 => 2,
                    _ => 3,
                };
                assert_eq!(
                    curve.target(temp, Some(c)),
                    c.clamp(old(temp), old(temp + 5))
                );
            }
        }
    }
    #[test]
    fn custom_release_thresholds() {
        let curve = Curve::parse(Some("# example\n0 1\n64 2 7\n80 3 2")).unwrap();
        curve.validate().unwrap();
        assert_eq!(curve.target(64, Some(1)), 2);
        assert_eq!(curve.target(57, Some(2)), 2);
        assert_eq!(curve.target(56, Some(2)), 1);
        assert_eq!(curve.target(77, Some(3)), 2);
        assert_eq!(curve.target(78, Some(3)), 3);
        assert_eq!(Curve::parse(Some(&curve.encode())).unwrap(), curve);
        let low = Curve::parse(Some("0 1")).unwrap();
        assert_eq!(low.target(94, Some(1)), 1);
        assert_eq!(low.target(95, Some(1)), 3);
        assert_eq!(low.target(96, Some(1)), 3);
    }
    #[test]
    fn rejects_invalid_curves() {
        for text in [
            "0 0\n50 2\n50 3",
            "0 2\n40 1",
            "0 0\n45 1 0",
            "0 0\n50 1 1\n51 2 10",
            "0 4",
            "0 0 99",
        ] {
            assert!(Curve::parse(Some(text)).and_then(|c| c.validate()).is_err());
        }
    }
}
#[test]
fn cooling_is_continuous_and_never_delays_heating() {
    use std::time::{Duration, Instant};
    let curve = Curve::parse(Some("0 0\n50 1\n70 2\n80 3")).unwrap();
    let mut cooling = Cooling::default();
    let start = Instant::now();
    let mut step = |sec, t, c| {
        cooling.target(
            &curve,
            t,
            Some(c),
            start + Duration::from_secs(sec),
            Duration::from_secs(6),
        )
    };
    assert_eq!(step(0, Some(44), 1), 1);
    assert_eq!(step(5, Some(45), 1), 1);
    assert_eq!(step(6, Some(44), 1), 1);
    assert_eq!(step(12, Some(44), 1), 0);
    assert_eq!(step(13, Some(71), 0), 2);
    assert_eq!(step(14, Some(63), 2), 2);
    assert_eq!(step(20, Some(39), 2), 1);
    assert_eq!(step(21, Some(95), 1), 3);
    assert_eq!(step(22, None, 0), 3);
    assert_eq!(step(23, Some(38), 3), 3);
    assert_eq!(
        cooling.target(
            &curve,
            Some(38),
            Some(3),
            start + Duration::from_secs(24),
            Duration::ZERO
        ),
        0
    );
}
#[test]
fn short_spikes_reset_but_emergencies_do_not_wait() {
    use std::time::{Duration, Instant};
    let mut delay = Cooling::default();
    let c = Curve::parse(None).unwrap();
    let p = settings::Settings::default();
    let start = Instant::now();
    let mut step = |n, t, state| delay.next(&c, t, state, start + Duration::from_secs(n), p);
    assert_eq!(step(0, Some(74), None), 2);
    assert_eq!(step(1, Some(74), Some(1)), 1);
    assert_eq!(step(2, Some(69), Some(1)), 1);
    assert_eq!(step(3, Some(71), Some(1)), 1);
    assert_eq!(step(4, Some(73), Some(1)), 1);
    assert_eq!(step(5, Some(73), Some(1)), 2);
    assert_eq!(step(6, Some(80), Some(2)), 3);
    assert_eq!(step(7, Some(95), Some(1)), 3);
    assert_eq!(step(8, None, Some(0)), 3);
    let immediate = settings::Settings { rise: 0, ..p };
    assert_eq!(delay.next(&c, Some(71), Some(0), start, immediate), 2);
    assert!(settings::Settings::parse("rise_seconds=12").is_err());
}

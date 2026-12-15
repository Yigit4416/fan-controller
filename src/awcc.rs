//! Read-only AWCC monitoring and diagnostic. Resource order follows Linux alienware-wmi-wmax.c.
//! The embedded script has no fan control or profile selection methods.
use crate::hwinfo::{self, Temps};
use std::os::windows::process::CommandExt;
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdin, Command, Stdio},
};

const SCRIPT: &str = include_str!("awcc.ps1");

#[derive(Default)]
struct Comparison {
    count: u32,
    absolute: f64,
    largest_under: f64,
}

impl Comparison {
    fn add(&mut self, reading: u8, reference: f64) {
        let diff = reference - f64::from(reading);
        self.count += 1;
        self.absolute += diff.abs();
        self.largest_under = self.largest_under.max(diff);
    }
}

#[derive(Default)]
struct Report {
    comparisons: BTreeMap<(u8, &'static str), Comparison>,
    readings: u32,
}

impl Report {
    fn temperatures(&mut self, data: &str, hw: Temps) -> Result<String, String> {
        let mut fields = data.split_whitespace();
        let n = fields.next().ok_or("Missing sample number")?;
        let mut line = format!("[{n}] AWCC");
        for pair in fields {
            let (id, raw) = pair.split_once('=').ok_or("Bad AWCC sample")?;
            let id: u8 = id.parse().map_err(|_| "Bad AWCC sensor ID")?;
            let label = match id {
                1 => "CPU",
                6 => "GPU",
                3 => "Front",
                _ => "Sensor",
            };
            line.push_str(&format!("  {label} #{id} "));
            let Some(t) = raw.parse::<u8>().ok().filter(|t| crate::smm::valid(*t)) else {
                line.push('-');
                continue;
            };
            line.push_str(&format!("{t} C"));
            self.readings += 1;
            for (name, value) in [("CPU", hw.cpu), ("GPU", hw.gpu)] {
                if let Some(reference) = value {
                    self.comparisons
                        .entry((id, name))
                        .or_default()
                        .add(t, reference);
                }
            }
        }
        let format_temp = |v| hwinfo::format_temp(v).replace('°', " ");
        Ok(format!(
            "{line}\n    HWiNFO  CPU (Tctl/Tdie) {}  GPU {}  iGPU {}",
            format_temp(hw.cpu),
            format_temp(hw.gpu),
            format_temp(hw.igpu)
        ))
    }

    fn finish(self) -> Result<(), String> {
        if self.readings == 0 {
            return Err("No valid AWCC temperature readings.".into());
        }
        if self.comparisons.is_empty() {
            println!("No paired HWiNFO readings. AWCC readings above are independent.");
        } else {
            println!("\nAWCC vs HWiNFO    Pairs    Mean absolute gap    Largest AWCC under-read");
            for ((id, label), stat) in self.comparisons {
                println!("#{id:<3} vs {label}       {:>4}             {:>5.1} C                 {:>5.1} C",stat.count,stat.absolute/f64::from(stat.count),stat.largest_under);
            }
            println!("Samples are asynchronous. Small gaps do not prove sensor identity.");
        }
        Ok(())
    }
}

fn command(script: &str) -> Command {
    let root = std::env::var_os("SystemRoot").expect("Windows system root");
    let mut ps = Command::new(
        std::path::PathBuf::from(root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"),
    );
    ps.creation_flags(crate::background::NO_WINDOW)
        .args(["-NoProfile", "-NonInteractive", "-NoLogo", "-Command"])
        .arg(script)
        .stdin(Stdio::null())
        .stdout(Stdio::piped());
    ps
}

const HANDOFF: &str = include_str!("handoff.ps1");

fn apply_profile(script: &str) -> Option<u8> {
    let mut child = command(script).stderr(Stdio::null()).spawn().ok()?;
    let mut out = crate::replies::Replies::new(child.stdout.take()?);
    let reply = out.next(&mut child);
    let _ = child.kill();
    let _ = child.wait();
    reply
        .ok()?
        .strip_prefix("RESTORED ")?
        .parse::<u8>()
        .ok()
        .filter(|n| (160..=165).contains(n))
}

#[cfg(not(test))]
pub fn handoff() -> Option<u8> {
    apply_profile(&format!("{HANDOFF}\n{SCRIPT}"))
}
#[cfg(test)]
pub fn handoff() -> Option<u8> {
    Some(160)
}

pub struct Monitor {
    child: Child,
    input: ChildStdin,
    output: crate::replies::Replies,
}

pub struct Snapshot {
    pub sensors: Vec<(u8, u8, u8)>,
    pub rpm: [Option<u16>; 2],
    pub limits: [Option<u16>; 2],
}

impl Monitor {
    #[cfg(test)]
    pub fn open() -> Option<Self> {
        Self::start("while ([Console]::ReadLine() -eq 'sample') { [Console]::WriteLine('DATA 62 43 0 0 4700 4700') }")
    }
    #[cfg(not(test))]
    pub fn open() -> Option<Self> {
        Self::start(&format!("$monitor = $true\n{SCRIPT}"))
    }

    fn start(script: &str) -> Option<Self> {
        let mut child = command(script)
            .stdin(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        Some(Self {
            input: child.stdin.take()?,
            output: crate::replies::Replies::new(child.stdout.take()?),
            child,
        })
    }

    pub fn sample(&mut self) -> Option<Snapshot> {
        writeln!(self.input, "sample").ok()?;
        self.input.flush().ok()?;
        let line = self.output.next(&mut self.child).ok()?;
        let fields: Vec<_> = line.split_whitespace().collect();
        let ["DATA", cpu, gpu, a, b, x, y] = fields.as_slice() else {
            return None;
        };
        let sensors: Vec<_> = [(1, 1, cpu), (6, 2, gpu)]
            .into_iter()
            .filter_map(|(id, k, raw)| {
                let temp = raw.parse().ok()?;
                crate::smm::valid(temp).then_some((id, k, temp))
            })
            .collect();
        if sensors.is_empty() {
            return None;
        }
        Some(Snapshot {
            sensors,
            rpm: [a, b].map(|v| v.parse().ok()),
            limits: [x, y].map(|v| v.parse().ok().filter(|&n| n > 0)),
        })
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn run(args: &[String]) -> Result<(), String> {
    let samples = match args {
        [] => 1,
        [arg] => arg.parse::<u8>().unwrap_or(0),
        _ => 0,
    };
    if !(1..=30).contains(&samples) {
        return Err("usage: fanctl awcc [1-30]".into());
    }
    let mut child = command(&format!("$samples = {samples}\n{SCRIPT}"))
        .spawn()
        .map_err(|e| format!("Cannot start PowerShell: {e}"))?;
    let stdout = child.stdout.take().expect("piped stdout");
    let mut report = Report::default();
    let result = BufReader::new(stdout).split(b'\n').try_for_each(|bytes| {
        let bytes = bytes.map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&bytes);
        let line = text.trim();
        if let Some(message) = line.strip_prefix("ERROR ") {
            return Err(message.to_string());
        }
        if let Some(data) = line.strip_prefix("TEMPS ") {
            println!(
                "{}",
                report.temperatures(data, hwinfo::read().unwrap_or_default())?
            );
        } else {
            println!("{line}");
        }
        Ok(())
    });
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    result?;
    if !status.success() {
        return Err(format!("AWCC query failed ({status})"));
    }
    report.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn comparisons_skip_missing_values() {
        let mut report = Report::default();
        let hw = Temps {
            cpu: Some(83.8),
            gpu: Some(46.),
            igpu: None,
        };
        let line = report.temperatures("1 1=56 6=45 9=- 3=255", hw).unwrap();
        assert!(line.contains("CPU #1 56 C") && line.contains("GPU #6 45 C"));
        report.temperatures("2 1=85 6=-", hw).unwrap();
        report.temperatures("3 1=60", Temps::default()).unwrap();
        assert_eq!(report.readings, 4);
        let cpu = &report.comparisons[&(1, "CPU")];
        assert_eq!(cpu.count, 2);
        assert!((cpu.largest_under - 27.8).abs() < 0.01);
        assert_eq!(report.comparisons.len(), 4);
    }

    #[test]
    fn invalid_counts_are_rejected() {
        for arg in ["0", "31", "-1", "1;exit"] {
            assert!(run(&[arg.into()]).is_err());
        }
    }

    #[test]
    fn simulated_firmware() {
        let mock = r#"
function Get-CimInstance { 'simulated' }
function Invoke-CimMethod($InputObject,$MethodName,$Arguments,$OperationTimeoutSec) {
    $key = $Arguments.arg2
    if ($InputObject -ne 'simulated') { throw 'Unexpected device' }
    if ($MethodName -eq 'Thermal_Information') {
        $table = @{2=0x01010202; 3=50; 259=51; 515=257; 771=262; 1283=151; 11=151; 12808=900; 12809=4800; 260=67; 1540=[uint32]::MaxValue; 12805=0; 12806=0}
    } elseif ($MethodName -eq 'GetFanSensors') {
        $table = @{12801=1; 12802=257; 13057=1; 13058=262}
    } else { throw 'Unexpected method' }
    return @{argr=$table[[int]$key]}
}
"#;
        let handoff = format!("{mock}\n{HANDOFF}\n{SCRIPT}")
            .replace("Get-CimInstance", "Get-MockDevice")
            .replace("Invoke-CimMethod", "Invoke-MockQuery")
            .replace("1283=151; 11=151", "1283=160; 11=160")
            .replace("throw 'Unexpected method'", "if ($MethodName -eq 'Thermal_Control' -and $key -eq 40961) { $script:applied = $true; return @{argr=0} }; throw 'Unexpected method'");
        assert_eq!(apply_profile(&handoff), Some(160));
        for broken in [
            handoff.replace("1283=160", "1283=161"),
            handoff.replace("argr=0", "argr=1"),
            handoff.replace("11=160", "11=$(if ($script:applied) {161} else {160})"),
            handoff.replace("13058=262", "13058=257"),
        ] {
            assert_eq!(apply_profile(&broken), None);
        }
        let script = format!("{mock}\n$samples = 1\n{SCRIPT}")
            .replace("Get-CimInstance", "Get-MockDevice")
            .replace("Invoke-CimMethod", "Invoke-MockQuery");
        let mut monitor = Monitor::start(&format!("$monitor=$true\n{script}")).unwrap();
        for _ in 0..2 {
            let snapshot = monitor.sample().unwrap();
            assert_eq!(snapshot.sensors, vec![(1, 1, 67)]);
            assert_eq!(snapshot.rpm, [Some(0), None]);
            assert_eq!(snapshot.limits, [Some(4800), None]);
        }
        let out = command(&script).output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success(),
            "{text} {}",
            String::from_utf8_lossy(&out.stderr)
        );
        for expected in [
            "Profile IDs: 151 | current: 151",
            "sensor IDs: 1 | min/max RPM: 900/4800",
            "TEMPS 1 1=67 6=-",
            "Fan 50 | 0 RPM | 0% | boost readback (raw): -",
        ] {
            assert!(text.contains(expected), "{text}");
        }
    }
}

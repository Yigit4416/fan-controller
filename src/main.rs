// fanctl: Dell G15 fan control through the Dell SMM WMI interface (Windows, run as Administrator).
// std only. Talks to WMI through ONE long-lived PowerShell child process.
use std::io::{BufRead, BufReader, Write};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::time::{Duration, Instant};
use std::{env, fs, thread};

const HYST: u8 = 5; // degrees C a temperature must fall below a threshold before stepping down
const HARD_MAX: u8 = 85; // at or above this, force the highest state regardless of the curve
const POLL_MS: u64 = 2000;
const DEFAULT_RESTORE: u8 = 2; // state applied on exit (the one you tested)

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

const PS_INIT: &str = r#"$ns='root\dcim\sysman\diagnostics';function S($c,$a,$b){try{$i=Get-CimInstance -Namespace $ns -ClassName LegacyDiags -ErrorAction Stop;$r=Invoke-CimMethod -InputObject $i -MethodName Execute -ErrorAction Stop -Arguments @{EaxLen=[uint32]4;EaxVal=[byte[]]@(($c -band 255),(($c -shr 8) -band 255),0,0);EbxLen=[uint32]4;EbxVal=[byte[]]@($a,$b,0,0);EcxLen=[uint32]4;EcxVal=[byte[]]@(0,0,0,0);EdxLen=[uint32]4;EdxVal=[byte[]]@(0,0,0,0)};'OK '+($r.EaxVal -join ',')}catch{'ERR '+($_.Exception.Message -replace '\s+',' ')}}"#;

struct Smm {
    _child: Child,
    inp: ChildStdin,
    out: BufReader<ChildStdout>,
}

impl Smm {
    fn new() -> Result<Smm, String> {
        let mut child = Command::new("powershell")
            .args(["-NoProfile", "-NoLogo", "-NonInteractive", "-Command", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("cannot start powershell: {e}"))?;
        let mut inp = child.stdin.take().ok_or("no stdin")?;
        let out = BufReader::new(child.stdout.take().ok_or("no stdout")?);
        writeln!(inp, "{PS_INIT}").map_err(|e| e.to_string())?;
        Ok(Smm { _child: child, inp, out })
    }

    /// One SMM call. Returns the 4 bytes of EAX.
    fn call(&mut self, cmd: u32, a: u8, b: u8) -> Result<[u8; 4], String> {
        writeln!(self.inp, "S {cmd} {a} {b}").map_err(|e| e.to_string())?;
        self.inp.flush().map_err(|e| e.to_string())?;
        loop {
            let mut line = String::new();
            let n = self.out.read_line(&mut line).map_err(|e| e.to_string())?;
            if n == 0 {
                return Err("powershell exited".into());
            }
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            if let Some(r) = line.strip_prefix("OK ") {
                let v: Vec<u8> = r.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                if v.len() < 4 {
                    return Err(format!("short reply: {line}"));
                }
                return Ok([v[0], v[1], v[2], v[3]]);
            }
            let msg = line.strip_prefix("ERR ").unwrap_or(line);
            if msg.contains("denied") || msg.contains("0x80041003") {
                return Err("access denied: run this from an elevated (Administrator) terminal".into());
            }
            return Err(msg.to_string());
        }
    }

    fn rpm(&mut self, fan: u8) -> Result<u16, String> {
        let e = self.call(0x02a3, fan, 0)?;
        Ok(u16::from_le_bytes([e[0], e[1]]))
    }
    fn nominal(&mut self, fan: u8, state: u8) -> Result<u16, String> {
        let e = self.call(0x04a3, fan, state)?;
        Ok(u16::from_le_bytes([e[0], e[1]]))
    }
    fn temp(&mut self, s: u8) -> Result<u8, String> {
        Ok(self.call(0x10a3, s, 0)?[0])
    }
    fn kind(&mut self, s: u8) -> Result<u8, String> {
        Ok(self.call(0x11a3, s, 0)?[0])
    }
    /// Your test showed one command moves both fans; we send to both anyway.
    fn set_state(&mut self, state: u8) -> Result<(), String> {
        for fan in 0..2u8 {
            self.call(0x01a3, fan, state)?;
        }
        Ok(())
    }
    /// (sensor id, type 1=CPU 2=GPU, temp C) for every responding sensor
    fn sensors(&mut self) -> Vec<(u8, u8, u8)> {
        (0..10u8)
            .filter_map(|s| Some((s, self.kind(s).ok()?, self.temp(s).ok()?)))
            .collect()
    }
}

fn valid(t: u8) -> bool {
    (1..120).contains(&t)
}

fn load_curve(path: &str) -> Result<Vec<(u8, u8)>, String> {
    let text = match fs::read_to_string(path) {
        Ok(t) => t,
        Err(_) => {
            println!("(no {path}, using built-in curve)");
            "0 0\n55 1\n70 2\n80 3\n".to_string()
        }
    };
    let mut v = Vec::new();
    for l in text.lines() {
        let l = l.split('#').next().unwrap_or("").trim();
        if l.is_empty() {
            continue;
        }
        let p: Vec<&str> = l.split_whitespace().collect();
        let t: u8 = p.first().and_then(|x| x.parse().ok()).ok_or(format!("bad line: {l}"))?;
        let s: u8 = p.get(1).and_then(|x| x.parse().ok()).ok_or(format!("bad line: {l}"))?;
        if s > 3 {
            return Err(format!("state must be 0-3: {l}"));
        }
        v.push((t, s));
    }
    if v.is_empty() {
        return Err("curve file is empty".into());
    }
    v.sort();
    Ok(v)
}

fn lookup(curve: &[(u8, u8)], t: u8) -> u8 {
    curve.iter().rev().find(|(th, _)| *th <= t).map(|x| x.1).unwrap_or(curve[0].1)
}

fn run(s: &mut Smm, curve: &[(u8, u8)]) -> Result<(), String> {
    let all = s.sensors();
    let mut ids: Vec<u8> = all.iter().filter(|x| (x.1 == 1 || x.1 == 2) && valid(x.2)).map(|x| x.0).collect();
    if ids.is_empty() {
        ids = all.iter().filter(|x| valid(x.2)).map(|x| x.0).collect();
    }
    if ids.is_empty() {
        return Err("no usable temperature sensor found (try `fanctl status`)".into());
    }
    println!("controlling from sensors {ids:?}, curve {curve:?}, hysteresis {HYST}C, hard max {HARD_MAX}C");
    println!("Ctrl+C restores the fans and exits.");
    let (mut cur, mut bad, mut n): (Option<u8>, u32, u32) = (None, 0, 0);
    while !STOP.load(SeqCst) {
        let t = ids.iter().filter_map(|&i| s.temp(i).ok()).filter(|&t| valid(t)).max();
        match t {
            Some(t) => {
                bad = 0;
                let up = lookup(curve, t);
                let down = lookup(curve, t.saturating_add(HYST));
                let want = if t >= HARD_MAX {
                    3
                } else {
                    match cur {
                        None => up,
                        Some(c) if up > c => up,
                        Some(c) if down < c => down,
                        Some(c) => c,
                    }
                };
                if cur != Some(want) {
                    println!("{t}C -> state {want}");
                }
                // re-assert every ~30 s in case the firmware or a resume from sleep reset it
                if cur != Some(want) || n % 15 == 0 {
                    s.set_state(want)?;
                }
                cur = Some(want);
            }
            None => {
                bad += 1;
                s.set_state(3)?; // cannot see a temperature: be safe
                cur = Some(3);
                if bad >= 3 {
                    return Err("temperature unreadable 3 times in a row".into());
                }
            }
        }
        n += 1;
        for _ in 0..(POLL_MS / 100) {
            if STOP.load(SeqCst) {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
    Ok(())
}

fn usage() {
    println!(
        "fanctl (run elevated)\n  status                  RPM + temperature sensors\n  states                  nominal RPM per fan state\n  set <0-3>               set both fans to a state\n  run [curve] [restore]   curve daemon (default fanctl.curve, restore state {DEFAULT_RESTORE})\n  raw <hexcmd> <a> <b>    raw SMM call, e.g. raw 0x02a3 0 0"
    );
}

fn main() {
    let a: Vec<String> = env::args().skip(1).collect();
    let cmd = a.first().map(String::as_str).unwrap_or("");
    if !matches!(cmd, "status" | "states" | "set" | "run" | "raw") {
        return usage();
    }
    let mut s = match Smm::new() {
        Ok(s) => s,
        Err(e) => return eprintln!("{e}"),
    };
    let res: Result<(), String> = match cmd {
        "status" => (|| {
            for f in 0..2u8 {
                println!("fan {f}: {} RPM", s.rpm(f)?);
            }
            for (id, k, t) in s.sensors() {
                let name = match k { 1 => "CPU", 2 => "GPU", 3 => "SODIMM", 5 => "ambient", _ => "other" };
                println!("sensor {id}: {t}C ({name}){}", if valid(t) { "" } else { "  [ignored]" });
            }
            Ok(())
        })(),
        "states" => (|| {
            for f in 0..2u8 {
                for st in 0..4u8 {
                    println!("fan {f} state {st}: nominal {} RPM", s.nominal(f, st)?);
                }
            }
            Ok(())
        })(),
        "set" => match a.get(1).and_then(|x| x.parse::<u8>().ok()) {
            Some(st) if st <= 3 => s.set_state(st),
            _ => Err("usage: set <0-3>".into()),
        },
        "raw" => (|| {
            let c = a.get(1).ok_or("usage: raw <hexcmd> <a> <b>")?;
            let c = u32::from_str_radix(c.trim_start_matches("0x"), 16).map_err(|e| e.to_string())?;
            let x: u8 = a.get(2).and_then(|v| v.parse().ok()).unwrap_or(0);
            let y: u8 = a.get(3).and_then(|v| v.parse().ok()).unwrap_or(0);
            println!("eax = {:?}", s.call(c, x, y)?);
            Ok(())
        })(),
        _ => {
            let curve_path = a.get(1).map(String::as_str).unwrap_or("fanctl.curve");
            let restore: u8 = a.get(2).and_then(|x| x.parse().ok()).unwrap_or(DEFAULT_RESTORE).min(3);
            match load_curve(curve_path) {
                Err(e) => Err(e),
                Ok(curve) => {
                    unsafe { SetConsoleCtrlHandler(Some(on_ctrl), 1) };
                    let r = catch_unwind(AssertUnwindSafe(|| run(&mut s, &curve)))
                        .unwrap_or_else(|_| Err("internal panic".into()));
                    let back = s.set_state(restore);
                    println!("fans restored to state {restore}{}", if back.is_err() { " (FAILED, run `fanctl set 2`)" } else { "" });
                    DONE.store(true, SeqCst);
                    r
                }
            }
        }
    };
    if let Err(e) = res {
        eprintln!("error: {e}");
    }
}

use std::process::{Child, ChildStdin, Command, Stdio};
use std::{io::Write, os::windows::process::CommandExt};
// Test executables never send WMI commands, including on error retries.
#[cfg(test)]
const PS_INIT: &str = r#"function S($c,$a,$b){if ($c -eq 419) { [IO.File]::AppendAllText($env:FANCTL_TEST_LOG, "$a=$b ") };'OK 0,0,0,0'}"#;
#[cfg(not(test))]
const PS_INIT: &str = r#"$ns='root\dcim\sysman\diagnostics';function S($c,$a,$b){try{$i=Get-CimInstance -Namespace $ns -ClassName LegacyDiags -ErrorAction Stop;$r=Invoke-CimMethod -InputObject $i -MethodName Execute -ErrorAction Stop -Arguments @{EaxLen=[uint32]4;EaxVal=[byte[]]@(($c -band 255),(($c -shr 8) -band 255),0,0);EbxLen=[uint32]4;EbxVal=[byte[]]@($a,$b,0,0);EcxLen=[uint32]4;EcxVal=[byte[]]@(0,0,0,0);EdxLen=[uint32]4;EdxVal=[byte[]]@(0,0,0,0)};'OK '+($r.EaxVal -join ',')}catch{'ERR '+($_.Exception.Message -replace '\s+',' ')}}"#;

pub struct Smm {
    child: Child,
    inp: ChildStdin,
    out: crate::replies::Replies,
}

impl Drop for Smm {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Smm {
    pub fn new() -> Result<Smm, String> {
        let root = std::env::var_os("SystemRoot").ok_or("Windows system root missing")?;
        let mut child = Command::new(
            std::path::PathBuf::from(root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"),
        )
        .creation_flags(crate::background::NO_WINDOW)
        .args(["-NoProfile", "-NoLogo", "-NonInteractive", "-Command", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("cannot start powershell: {e}"))?;
        let mut inp = child.stdin.take().ok_or("no stdin")?;
        let out = crate::replies::Replies::new(child.stdout.take().ok_or("no stdout")?);
        writeln!(inp, "{PS_INIT}").map_err(|e| e.to_string())?;
        Ok(Smm { child, inp, out })
    }

    /// One SMM call. Returns the 4 bytes of EAX.
    pub fn call(&mut self, cmd: u32, a: u8, b: u8) -> Result<[u8; 4], String> {
        writeln!(self.inp, "S {cmd} {a} {b}").map_err(|e| e.to_string())?;
        self.inp.flush().map_err(|e| e.to_string())?;
        loop {
            let line = self.out.next(&mut self.child)?;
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
                return Err(
                    "access denied: run this from an elevated (Administrator) terminal".into(),
                );
            }
            return Err(msg.to_string());
        }
    }

    pub fn rpm(&mut self, fan: u8) -> Result<u16, String> {
        let e = self.call(0x02a3, fan, 0)?;
        Ok(u16::from_le_bytes([e[0], e[1]]))
    }
    pub fn nominal(&mut self, fan: u8, state: u8) -> Result<u16, String> {
        let e = self.call(0x04a3, fan, state)?;
        Ok(u16::from_le_bytes([e[0], e[1]]))
    }
    pub fn temp(&mut self, s: u8) -> Result<u8, String> {
        Ok(self.call(0x10a3, s, 0)?[0])
    }
    pub fn kind(&mut self, s: u8) -> Result<u8, String> {
        Ok(self.call(0x11a3, s, 0)?[0])
    }
    /// Your test showed one command moves both fans; we send to both anyway.
    pub fn set_state(&mut self, state: u8) -> Result<(), String> {
        for fan in 0..2u8 {
            self.call(0x01a3, fan, state)?;
        }
        Ok(())
    }
    /// (sensor id, type 1=CPU 2=GPU, temp C) for every responding sensor
    pub fn sensors(&mut self) -> Vec<(u8, u8, u8)> {
        (0..10u8)
            .filter_map(|s| Some((s, self.kind(s).ok()?, self.temp(s).ok()?)))
            .collect()
    }
}

pub fn valid(t: u8) -> bool {
    (1..120).contains(&t)
}

pub fn label(kind: u8) -> &'static str {
    match kind {
        1 => "CPU",
        2 => "GPU",
        3 => "SODIMM",
        5 => "Ambient",
        _ => "Other",
    }
}

use crate::{
    controller::{self, DEFAULT_RESTORE},
    curve::{load_curve, DEFAULT_PATH},
    smm::{label, valid, Smm},
};
fn usage() {
    println!(
        r#"fanctl   Dell G15 fan controller for Windows

Usage: fanctl [command]
Without a command, starts or reuses background fan control and opens the dashboard.
Closing the window leaves control running. State 0 can stop both fans.

First run
  --preview            Simulated dashboard, no hardware access. Saves write files.
  --monitor            Live dashboard without starting a worker. S can reload one.
  --help               Show this guide. Press ? or F1 inside the dashboard.

Background control
  start                Start or reuse the worker without opening the dashboard
  curve-status         Show active folder, curve, requested state and delays
  stop                 Request Dell profile handoff. Fallback is fixed state 2.

Diagnostics
  awcc [1-30]          Read Dell sensors, profiles and fans, optionally compare HWiNFO
  temps                Read HWiNFO shared memory only
  status               Read Dell SMM RPM and sensors, plus optional HWiNFO
  states               List nominal RPM for each fan state

Advanced hardware commands
  run [--smm-only] [curve] [restore]
                       Foreground control. Ctrl+C requests Dell profile handoff.
                       Explicit restore 0-3 selects a fixed state. SMM-only defaults to {DEFAULT_RESTORE}.
  set <0-3>            Request a fixed state for both fans without a controller
  raw <hexcmd> <a> <b> Send a raw SMM command. May change hardware settings.

Run Dell hardware commands from an administrator terminal in your curve folder.
Use 1-4 for tabs, C for active control, S to save the selected tab and Q for exit."#
    );
}

pub fn execute(a: Vec<String>) {
    let cmd = a.first().map(String::as_str).unwrap_or("");
    if cmd == "temps" || cmd == "status" {
        match crate::hwinfo::read() {
            Some(t) => println!(
                "HWiNFO  CPU (Tctl/Tdie): {}  GPU: {}  iGPU: {}",
                crate::hwinfo::format_temp(t.cpu),
                crate::hwinfo::format_temp(t.gpu),
                crate::hwinfo::format_temp(t.igpu)
            ),
            None => println!(
                "HWiNFO unavailable or stale. Enable Shared Memory Support and open Sensors."
            ),
        }
        if cmd == "temps" {
            return;
        }
    }
    if !matches!(cmd, "status" | "states" | "set" | "run" | "raw") {
        return usage();
    }
    let _lease = if matches!(cmd, "run" | "set" | "raw") {
        match crate::background::writer() {
            Ok(w) => Some(w),
            Err(e) => return eprintln!("error: {e}"),
        }
    } else {
        None
    };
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
                let name = label(k).to_ascii_lowercase();
                println!(
                    "Dell SMM sensor {id}: {t}C ({name}){}",
                    if valid(t) { "" } else { "  [ignored]" }
                );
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
            let c =
                u32::from_str_radix(c.trim_start_matches("0x"), 16).map_err(|e| e.to_string())?;
            let x: u8 = a.get(2).and_then(|v| v.parse().ok()).unwrap_or(0);
            let y: u8 = a.get(3).and_then(|v| v.parse().ok()).unwrap_or(0);
            println!("eax = {:?}", s.call(c, x, y)?);
            Ok(())
        })(),
        _ => {
            let smm_only = a.get(1).is_some_and(|v| v == "--smm-only");
            let index = 1 + usize::from(smm_only);
            let curve_path = a.get(index).map(String::as_str).unwrap_or(DEFAULT_PATH);
            let restore = match a.get(index + 1) {
                Some(value) => match value.parse::<u8>() {
                    Ok(n @ 0..=3) => Some(n),
                    _ => return eprintln!("Restore must be 0–3 or omitted for the default."),
                },
                None => smm_only.then_some(DEFAULT_RESTORE),
            };
            match load_curve(curve_path) {
                Err(e) => Err(e),
                Ok((curve, builtin)) => {
                    if builtin {
                        println!("(no {curve_path}, using built-in curve)");
                    }
                    controller::start(&mut s, &curve, restore, smm_only)
                }
            }
        }
    };
    if let Err(e) = res {
        eprintln!("error: {e}");
    }
}

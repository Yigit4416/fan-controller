# fanctl

A tiny command-line fan controller for Dell G15 laptops on Windows. It talks to the Dell SMM interface through WMI, the same interface the Linux `dell-smm-hwmon` driver uses, so you can set fan states directly and run your own temperature curve.

Written in Rust, standard library only, no dependencies.

## Read this first

**This tool can switch your laptop's fans off. Use it at your own risk.**

- While `fanctl run` is active, the firmware does not step in to protect the machine. If the fans are off and the laptop gets hot, nothing but this program brings them back.
- If the program is killed (Task Manager, crash, power loss to the terminal), the fans **stay in the last state they were set to**. To recover, run `fanctl set 2`, or reboot.
- The SMM interface is reverse-engineered and undocumented by Dell. Command codes and sensor numbering may differ on other models or BIOS versions.
- Built-in safety: forced top fan state at 85 C or above, top state if temperatures cannot be read, and a restore to a fixed state on exit. These reduce risk but are not a guarantee.
- Always keep a temperature monitor (HWiNFO or similar) open the first time you try a new curve.

No warranty of any kind. See the license.

## Tested on

- Dell G15 5525 (Ryzen 5 6600H, RTX 3050), Windows 11
  <!-- TODO: edit this list after you test the built exe. Only list what you really ran. -->

Other G15 models (5511, 5515, 5520, 5530) probably expose the same interface but are **untested**. Reports are welcome.

## Requirements

- Windows 10 or 11, Windows PowerShell 5.1 (included with Windows)
- An **elevated** terminal (Run as administrator). Without it, WMI returns "access denied".
- Rust, only if you build from source

## Build

```
cargo build --release
```

The binary is `target\release\fanctl.exe`.

## Usage

Run from an elevated terminal:

| Command | What it does |
| --- | --- |
| `fanctl status` | Fan RPMs and all temperature sensors (labelled CPU, GPU, etc.) |
| `fanctl states` | Nominal RPM of each fan state. Run this first. |
| `fanctl set <0-3>` | Set both fans to a state. 0 is off, 3 is the highest. |
| `fanctl run [curve] [restore]` | Follow a curve file. Defaults: `fanctl.curve`, restore state 2. |
| `fanctl raw <hexcmd> <a> <b>` | Send a raw SMM call, for experimenting. |

### Curve file

One `temperature state` pair per line, `#` starts a comment:

```
# temp_C  state
0   0
55  1
70  2
80  3
```

The fans have only four states, so this is a stepped curve, not a smooth one. Check what each state means on your machine with `fanctl states` before choosing thresholds.

Behaviour of `run`:

- Checks the hottest CPU/GPU sensor every 2 seconds.
- Steps up immediately, steps down only after the temperature is 5 C below the threshold.
- Forces state 3 at 85 C or above.
- Re-sends the current state about every 30 seconds in case the firmware or a wake from sleep reset it.
- On Ctrl+C or closing the window, sets the fans to the restore state (default 2) and exits.

## How it works

Calls go to the `LegacyDiags.Execute` method in the `root\dcim\sysman\diagnostics` WMI namespace. The commands used:

| Code | Meaning |
| --- | --- |
| `0x01a3` | Set fan state (fan number, state 0-3) |
| `0x02a3` | Get fan speed in RPM |
| `0x04a3` | Get nominal RPM for a fan state |
| `0x10a3` / `0x11a3` | Get sensor temperature / sensor type |

To avoid starting PowerShell on every call, fanctl keeps a single PowerShell process open and sends all calls through it. That process is the main memory cost.

## Known limits

- On the tested machine, one set-state command affected both fans, so they cannot be controlled independently.
- No way yet to hand control back to the firmware's automatic mode other than restoring a fixed state or rebooting. The `0x31a3` / `0x35a3` "enable automatic control" commands exist in the Linux driver docs, which warn they cause severe side effects on many machines, so they are not used. You can experiment with `fanctl raw` at your own risk.
- Unsigned executables that use WMI as administrator can trigger SmartScreen or antivirus warnings.

## Credits

- The SMM command codes come from the Linux kernel's `dell-smm-hwmon` documentation.
- [TCC-G15](https://github.com/AlexIII/tcc-g15) by AlexIII and the kernel's `alienware-wmi` documentation for background on the G-series thermal interface.

Not affiliated with or endorsed by Dell. Dell and Alienware are trademarks of Dell Inc.

## License

MIT (or your choice). See `LICENSE`.

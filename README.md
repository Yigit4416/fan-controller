# fanctl

[![Windows build](https://github.com/Yigit4416/fan-controller/actions/workflows/build.yml/badge.svg)](https://github.com/Yigit4416/fan-controller/actions/workflows/build.yml) · [Releases](https://github.com/Yigit4416/fan-controller/releases) · [License](LICENSE)

A Windows terminal dashboard for the Dell G15. Watch CPU and GPU temperatures, edit a stepped fan curve, save presets and see exactly which curve the background controller has loaded. The dashboard uses Ratatui. Dell sensor readings work without HWiNFO.

> [!WARNING]
> **Running `fanctl.exe` with no arguments starts fan control.** Closing the window leaves it running. State 0 can stop both fans. Start with `--preview`, then check live readings with `--monitor`. Keep an eye on temperatures and actual RPM when trying a new curve.

[First run](#first-run) · [Dashboard keys](#dashboard-keys) · [Curves and presets](#curves-and-presets) · [Temperature averaging](#temperature-averaging) · [Timing](#timing) · [Stopping](#stopping) · [Troubleshooting](#troubleshooting) · [Commands](#commands) · [Build](#build)

> [!IMPORTANT]
> **Upgrading from v0.2.0?** Version 0.2.1 uses a **60-second rolling average** for ordinary fan changes, even with an older settings file. Stop the old worker with `.\fanctl.exe stop` and check the [stop result](#stopping). Close the old dashboard and back up your files before updating. Keep your existing curve if you have customized it. To keep v0.2.0 behavior, set `average_seconds=0` in `fanctl.settings` before starting the new controller.

## First run

Development hardware is a **Dell G15 5525** with Ryzen 5 6600H, RTX 3050 and Windows 11. Other models and BIOS revisions are unverified. Live control requires Dell's AWCC WMI provider, the LegacyDiags SMM interface and Windows PowerShell. Use an interactive terminal at least 64 × 22 characters. Windows Terminal at 96 × 30 or larger gives the charts more room.

### 1. Explore without touching the fans

Extract `fanctl-windows-x64.zip` from [Releases](https://github.com/Yigit4416/fan-controller/releases) into a writable folder, or [build from source](#build). Open PowerShell **in the extracted folder**. The commands below assume the executable is there.

```powershell
.\fanctl.exe --preview
```

Press **?** or **F1** for help on the current tab. Use **← / →** to browse the guide and **Esc** to return. Preview simulates all readings and needs no administrator access. **S** and **N** still write real files. Use a separate folder to experiment.

### 2. Check your Dell readings

Open an administrator PowerShell in the same folder. Run these commands one at a time.

```powershell
.\fanctl.exe awcc 3
.\fanctl.exe states
.\fanctl.exe --monitor
```

- Look for AWCC fan **50** linked to CPU sensor **1** and fan **51** linked to GPU sensor **6**. Both temperatures should be available and plausible. Compare them with a trusted monitor before enabling control.
- `states` shows nominal RPM. The dashboard shows measured RPM. A dash means missing data. Zero is a reported reading.
- `--monitor` starts no controller. It can show a curve already running, and **S** can reload that controller if it uses this folder. Press **Q**, then **Enter** to close the dashboard.

If the layout differs or the readings look wrong, stay in monitoring mode. A working dashboard alone does not establish compatibility with fan control.

### 3. Start and verify the curve

Review `fanctl.curve` first. Start the dashboard from your curve folder.

```powershell
.\fanctl.exe
```

Press **C** to check the active folder, curve, [live and averaged temperatures](#temperature-averaging), requested state, thresholds and delays. Watch the RPM bars as load changes. Reopening fanctl reuses an existing background controller, even if you launch it from another folder.

**Q → Enter** closes the dashboard and keeps the curve running. To stop the controller, choose the second option or use these commands from another administrator terminal.

```powershell
.\fanctl.exe curve-status
.\fanctl.exe stop
```

Read the [stop result](#stopping) before assuming Dell has resumed automatic cooling.

## Dashboard keys

| Where | Keys | What happens |
| --- | --- | --- |
| Any tab | **?** or **F1** | Open the quick guide. Use arrows or **1–4** for help pages and **Esc** to return. |
| Any tab | **1–4**, **Tab**, **Shift+Tab** | Jump to a tab, move forward or go back. |
| Any tab | **C** | Inspect the background controller. **Esc** returns to your draft. |
| 1 · Dashboard | | Check CPU/GPU history, session ranges, fan RPM and controller status. **LIVE** refers to sampling. Check the state beside it for control. |
| 2 · Fan curve | **↑↓**, **Enter**, **←→** or **−/+** | Select a row, cycle through temperature, state and gap, then adjust the selected field. |
| 2 · Fan curve | **A**, **D** or **Delete** | Insert after the current row or remove it. The base row stays at 0°C. |
| 2 · Fan curve | **N**, **P** | Save a named copy or load a preset into the editor. |
| 3 · Sensors | | Compare Dell and optional HWiNFO readings, including session lows and highs. |
| 4 · Settings | **↑↓**, **←→** | Select and adjust. On a delay or the temperature average, **Enter** opens numeric entry. Type seconds, then **Enter** to accept or **Esc** to cancel. |
| 2 or 4 | **S**, **R** | Save the current tab or discard its edits and reload from disk. |
| Any tab | **Q**, **Esc** or **Ctrl+C** | Open the exit menu. Use **↑↓** and **Enter** to choose. **Esc** cancels. Exiting discards unsaved drafts. |

## Curves and presets

### Save your first preset

1. On **2 · Fan curve**, select a threshold with **↑↓**. Use **Enter** to highlight a field and **←→** to change it.
2. Press **N**, type a name such as `Work` and press **Enter**. This creates `profiles/Work.curve` and stages it. Use 1–24 ASCII letters, digits, hyphens or underscores. Existing copies are protected from overwrite.
3. Press **S** to write `fanctl.curve`. In a live dashboard with a same-folder worker, wait for **Applied to background controller**, then press **C** to verify.
4. To switch later, save or discard any edits, press **P**, choose a preset and press **Enter**, then **S**. Editing a loaded preset leaves its named copy intact. Use **N** for a new version.

A preset stores curve points and gaps. Presets share the sampling interval, averaging window and delays. Only one curve runs at a time.

### What gets saved and applied?

All paths are relative to the **working directory** where you started fanctl.

| File | Purpose |
| --- | --- |
| `fanctl.curve` | Default curve for this folder. The release includes a starter file. |
| `fanctl.settings` | Dashboard and controller preferences. Created when you save Settings. |
| `profiles/*.curve` | Named copies created with **N**. Loading one is a draft until **S**. |

**Saved** means the file was written. A live save signals a same-folder background worker to reread **both** files on its next poll. **Applied** means that worker reported a newer revision matching the expected curve and settings. An invalid reload keeps the previous configuration running. If confirmation is missing, use **C** or `curve-status`.

Preview saves, external file edits and saves in a different folder do not signal the worker. After an external edit, press **R** on the relevant tab, review it, then **S** in the worker's folder. Foreground `run` reads files only at startup.

### Read a curve

Each row is `temperature_C  state  [gap_C]`. The v0.2.1 ZIP includes [a starter curve](fanctl.curve) with thresholds at 55, 75 and 85°C. If the file is missing, fanctl uses the **built-in fallback** below.

```text
# Temperature   State   Gap (optional)
0               0
55              1
70              2       5
80              3
```

When the **curve input** reaches **70°C**, the example requests state 2 after the step-up delay. On the way down, it holds state 2 at **65°C**. The step-down timer can start only **below 65°C**. This temperature gap is called hysteresis. It prevents repeated switches near a threshold.

- Start at 0°C. Use unique increasing thresholds up to 95°C in the editor. States must stay level or increase. Gaps are 1–10°C and default to 5°C. Keep the drop thresholds in order.
- `#` starts a comment. The editor collects comments at the top when saving.
- Both fans receive the same state request, **0–3**. Adding rows or presets cannot add physical speeds. A raw AWCC boost reading does not prove finer control.
- State 3 is the highest request fanctl sends. [Dell SMM behavior varies by firmware](https://docs.kernel.org/hwmon/dell-smm-hwmon.html). On some systems 3 can mean automatic control. Verify actual RPM.

## Timing

| Setting | File key | Values | Default |
| --- | --- | --- | --- |
| Dashboard interval | `monitor_seconds` | 1, 2, 3 or 5 s | 2 s |
| Chart history | `history_samples` | 16, 31 or 61 samples | 31 |
| Controller interval | `control_seconds` | 1 or 2 s | 2 s |
| Step-up delay | `rise_seconds` | 0–10 whole seconds | 2 s |
| Step-down delay | `cooldown_seconds` | 0–120 whole seconds | 6 s |
| Temperature average | `average_seconds` | 0–120 whole seconds | 60 s |

Display changes take effect immediately. Press **S** to persist them and apply control changes. The settings file uses one `key=value` per line, for example `rise_seconds=4`.

### Temperature averaging

The dashboard charts show live readings. The controller uses a rolling average to smooth short spikes. It updates on every poll, so you don't have to wait a full minute for the first reading.

1. Open **4 · Settings**, select **Temperature average** and press **Enter**.
2. Type a window in seconds and press **Enter** again. Try **30** for a quicker response, **60** for the default or **0** to use the live reading. Longer windows can delay fan increases under sustained load.
3. Press **S**. With a running controller in the same folder, wait for **Applied to background controller**.
4. Press **C** or run `.\fanctl.exe curve-status` to verify the active window. With averaging disabled, the controller shows **Mean off**.

For example, at the default two-second controller interval, a full minute typically contains 30 samples. If 29 are 60°C and the latest is 78°C, the controller shows:

```text
Live 78°C  ·  60s mean 61°C  ·  Input 61°C
```

| Reading | How to interpret it |
| --- | --- |
| **Live** | The hottest valid controller reading at the latest poll. CPU and GPU temperatures are never averaged together. |
| **60s mean** | The arithmetic mean of the hottest readings in the last minute, rounded up to the next whole degree. Each poll contributes one sample. |
| **Input** | The temperature used to look up the fan state. With the starter curve, the example stays in state 1. A live reading of 85°C would request state 3 immediately, even with a cool average. |

The controller uses the samples available since startup. Changing the controller interval or averaging window clears the sample history and restarts the delay timers. Losing a required sensor while running clears the history and requests state 3. The live state 3 threshold, its cooling gap and the 95°C override take precedence over a cooler average.

### How the delays interact

The controller applies the delays **after** choosing the curve input. Setting `average_seconds=0` leaves both delays and the temperature gaps in place.

**To reduce short bursts**, adjust step-up on tab **4**. Demand must stay above the current state for the chosen time. A dip resets the timer. **To avoid repeated slowdowns**, increase step-down. The worker waits for continuous cooling and uses the highest target seen during that wait. A rebound to the current state resets the timer. Zero disables the corresponding timer. The temperature gap still applies.

Decisions happen on controller polls, so a delay can take longer than its setting. Changing the dashboard interval alone has no effect on fan response. The first control reading, requests for state 3, missing required sensors during control and the **95°C override** bypass step-up. A curve can request state 3 earlier. The worker reasserts its request about every 30 seconds.

## Stopping

Use **Q → Stop and request Dell profile** or `.\fanctl.exe stop`. Closing the window keeps background control running. No service, login task or startup entry is installed.

| Result | What to do |
| --- | --- |
| Dell profile reapplied and read back | Open `--monitor` and watch both RPMs as temperatures change during ordinary use. Profile readback alone cannot prove automatic fan regulation. |
| Fixed state 2 | The worker stopped, but the Dell handoff was unconfirmed. Check RPM and select a thermal profile in Dell software. |
| Stop unconfirmed | Check `curve-status`, temperatures and RPM immediately. Do not assume control has been restored. |
| Already off | No hardware change was requested. This command cannot undo an earlier manual `set`. |

The worker checks the fan layout and asks Dell to reapply the **currently active** firmware-listed profile in the range 160–165. It checks the command result and profile readback. On success it sends no final fixed-state command. Custom mode, G-mode, unsupported IDs or a failed check trigger a fixed state 2 fallback. If the fallback fails too, restoration is unconfirmed.

A crash, forced termination or logout can leave the last state in effect. If cooling looks wrong, stop demanding workloads, check Dell's thermal settings and reboot if necessary. Stop the worker before updating. Older workers keep their original stop behavior until restarted. Back up your curve, settings and presets before extracting a new release.

## Troubleshooting

**The dashboard and controller temperatures differ.** The dashboard prefers fresh HWiNFO CPU Tctl/Tdie and dedicated GPU readings when available. Otherwise it uses Dell AWCC, with a legacy SMM fallback for monitoring. A source change resets chart history. The normal controller requires **both** AWCC readings at startup and uses the hotter one. Fresh HWiNFO CPU, GPU or iGPU readings can raise that input. Press **C** to check the value driving the curve.

**I want to compare readings.** In HWiNFO64 open **Main Settings → General / User Interface → Shared Memory Support** and leave Sensors running. Check `.\fanctl.exe temps`. Readings older than six seconds are ignored. The following command collects 15 samples about two seconds apart.

```powershell
.\fanctl.exe awcc 15 | Tee-Object -FilePath .\awcc-report.txt
```

The report includes profile IDs, sensor links, RPM limits, measured speeds and optional boost readback. Without HWiNFO it still reports Dell data. The two sources sample independently.

**Start failed or Failsafe / 3 appeared.** Check administrator access, `awcc 3`, `status` and the two configuration files. The worker checks both AWCC temperatures and SMM fan RPM access before taking control. Losing either required temperature while running requests state 3. A failed state write also triggers a retry at state 3. Check actual RPM.

**My edits seem to have no effect.** Press **C** to compare the active folder and curve with your draft. Check for a pending or rejected save. Worker snapshots expire after ten seconds. If another fanctl writer is active, stop it normally before starting a different one.

## Commands

Run `.\fanctl.exe --help` for a terminal reference. Append one of these arguments to `.\fanctl.exe`.

| Argument | Purpose |
| --- | --- |
| *(none)* | Start or reuse the background controller and open the dashboard. |
| `--preview` / `--monitor` | Simulated dashboard / live dashboard without automatic startup. |
| `start` / `curve-status` / `stop` | Start without a dashboard, inspect the worker or stop it. |
| `awcc [1-30]` | Read Dell AWCC diagnostics. Defaults to one sample. |
| `temps` | Read optional HWiNFO shared memory without Dell WMI or elevation. |
| `status` / `states` | Read SMM sensors and RPM / nominal RPM per state. |
| `run [--smm-only] [curve] [restore]` | Foreground control. Ctrl+C requests Dell handoff. An explicit 0–3 selects a fixed exit state. Legacy SMM-only mode defaults to fixed state 2 and can underestimate CPU temperature. |
| `set <0-3>` | One manual request for both fans. No monitoring or automatic restoration. |
| `raw <hexcmd> <a> <b>` | Advanced SMM access. May change hardware settings. Avoid unknown commands. |

Background control, foreground `run`, `set` and `raw` share a single writer lock. It cannot prevent another vendor utility from changing fan behavior.

## Build

Use a current stable Rust toolchain on Windows. Build and preview from the repository root.

```powershell
cargo build --release --locked
.\target\release\fanctl.exe --preview
```

Keep running from the same working directory to use the same files. For the examples above, substitute `.\target\release\fanctl.exe` for `.\fanctl.exe`. A plain `cargo run` starts live control.

```powershell
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

The [Windows workflow](.github/workflows/build.yml) checks pull requests, pushes to `main` and `v*` tags. Tests simulate the hardware interfaces. The workflow packages the executable, repository curve, README and license. Only version tags publish a GitHub release.

## Credits and license

fanctl reads Dell AWCC sensors and sends combined fan requests through `LegacyDiags.Execute`. The implementation draws on [TCC-G15's AWCC notes](https://github.com/AlexIII/tcc-g15/blob/master/WMI-AWCC-doc.md), the [Linux Alienware WMI driver](https://github.com/torvalds/linux/blob/master/drivers/platform/x86/dell/alienware-wmi-wmax.c) and the [Dell SMM driver documentation](https://docs.kernel.org/hwmon/dell-smm-hwmon.html).

Independent project, unaffiliated with Dell. Distributed under the [GNU General Public License v3](LICENSE), without warranty.

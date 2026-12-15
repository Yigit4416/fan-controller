use super::actions::Dialog;
use super::model::*;
use crate::{
    curve::HARD_MAX,
    smm::{label, valid},
};
use ratatui::{
    prelude::*,
    widgets::{
        canvas::{Canvas, Line as Stroke, Points},
        Block, BorderType, Borders, Gauge, Paragraph,
    },
};
use Color::Rgb;
const BASE: Color = Rgb(17, 17, 27);
const PANEL: Color = Rgb(30, 30, 46);
const EDGE: Color = Rgb(69, 71, 90);
const TEXT: Color = Rgb(205, 214, 244);
const MUTED: Color = Rgb(166, 173, 200);
const BLUE: Color = Rgb(137, 180, 250);
const MAUVE: Color = Rgb(203, 166, 247);
const MINT: Color = Rgb(148, 226, 213);
const GOLD: Color = Rgb(249, 226, 175);
const RED: Color = Rgb(243, 139, 168);

fn heat(t: u8, normal: Color) -> Color {
    match t {
        HARD_MAX.. => RED,
        75.. => GOLD,
        _ => normal,
    }
}
fn line(f: &mut Frame, a: Rect, y: u16, l: impl Into<Line<'static>>) {
    if y < a.height {
        f.render_widget(l.into(), Rect::new(a.x, a.y + y, a.width, 1));
    }
}
fn panel(f: &mut Frame, a: Rect, title: impl Into<String>, color: Color) -> Rect {
    let b = Block::new()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(EDGE)
        .bg(PANEL)
        .title(format!(" {} ", title.into()).fg(color).bold())
        .padding(ratatui::widgets::Padding::horizontal(1));
    let inner = b.inner(a);
    f.render_widget(b, a);
    inner
}
pub fn draw(f: &mut Frame, app: &App) {
    let area = f.area();
    f.render_widget(Block::new().bg(BASE).fg(TEXT), area);
    if area.width < 64 || area.height < 22 {
        line(f, area, 0, "Resize to 64 × 22  ·  Q Enter quits".fg(GOLD));
        if app.dialog.is_some() {
            popup(f, area, app);
        }
        return;
    }
    let area = area.inner(Margin::new(if area.width >= 86 { 2 } else { 1 }, 0));
    let [head, tabs, body, foot] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Length(2),
        Constraint::Fill(1),
        Constraint::Length(2),
    ])
    .areas(area);
    line(
        f,
        head,
        0,
        Line::from(vec![
            " ◉ fanctl ".fg(BASE).bg(MINT).bold(),
            (if area.width < 76 {
                "   Dell G15"
            } else {
                "   Dell G15  /  Thermal monitor"
            })
            .fg(MUTED),
        ]),
    );
    let status = if app.preview {
        " ● PREVIEW ".fg(GOLD)
    } else if app.error.is_some() {
        " ● OFFLINE ".fg(RED)
    } else if app.history.is_empty() {
        " ○ CONNECTING ".fg(GOLD)
    } else {
        " ● LIVE ".fg(MINT)
    };
    line(
        f,
        head,
        0,
        Line::from(vec![
            if app.preview {
                "MONITOR".fg(MUTED)
            } else if app.control_error.is_some() {
                "START FAILED".fg(RED)
            } else {
                app.control.label().fg(match app.control {
                    crate::background::Status::Running(_) => MINT,
                    crate::background::Status::Failsafe => RED,
                    _ => GOLD,
                })
            },
            " ".into(),
            status.bold(),
        ])
        .right_aligned(),
    );
    let mut nav = vec![];
    for (i, name) in ["Dashboard", "Fan curve", "Sensors", "Settings"]
        .iter()
        .enumerate()
    {
        let text = format!(" {}  {} ", i + 1, name);
        nav.push(if i == app.tab {
            text.bg(MAUVE).fg(BASE).bold()
        } else {
            text.fg(MUTED)
        });
        nav.push(" ".into());
    }
    line(f, tabs, 0, Line::from(nav));
    match app.tab {
        0 => dashboard(f, body, app),
        1 => curve(f, body, app),
        2 => sensors(f, body, app),
        _ => settings(f, body, app),
    }
    let (hint, note) = match app.tab {
        1 => (
            "↑↓ Row  Enter Field  ←→ Adjust  A Add  D Delete",
            if app.preview {
                "S Save   R Reload   N Save preset   P Presets"
            } else {
                "S Apply   R Reload   N Save preset   P Presets"
            },
        ),
        3 => (
            "↑↓ Select    ←→ Adjust    S Save    R Reload",
            "Tab Navigate    1–4 Jump",
        ),
        _ => ("", "Tab Navigate   1–4 Jump   C Controller"),
    };
    if let Some(e) = &app.control_error {
        line(f, foot, 0, e.clone().fg(RED));
    } else if app.tab == 0
        && matches!(
            app.control,
            crate::background::Status::Running(_) | crate::background::Status::Failsafe
        )
    {
        line(
            f,
            foot,
            0,
            if let Some(s) = &app.active {
                format!("Active  {}  ·  {}", s.profile(), s.curve.summary()).fg(MINT)
            } else {
                "Worker details unavailable  ·  Check version".fg(GOLD)
            },
        );
    } else if !app.preview && app.tab == 0 && app.current.hw.cpu.is_none() {
        line(
            f,
            foot,
            0,
            (if app.current.awcc {
                "AWCC monitoring   ·   3 Sensors"
            } else {
                "Dell CPU may differ from Tctl/Tdie. See Sensors."
            })
            .fg(GOLD),
        );
    } else {
        line(f, foot, 0, hint.fg(MUTED));
    }
    line(f, foot, 1, note.fg(MINT));
    line(
        f,
        foot,
        1,
        Line::from("? Help  Q Quit".fg(TEXT)).right_aligned(),
    );
    if app.pending.is_some() {
        line(f, tabs, 1, "◌ Saved  ·  Waiting for controller…".fg(GOLD));
    } else if !app.notice.is_empty() {
        line(
            f,
            tabs,
            1,
            app.notice.clone().fg(if app.notice.starts_with("Applied") {
                MINT
            } else {
                GOLD
            }),
        );
    }
    if app.dialog.is_some() {
        popup(f, area, app);
    }
}

fn dashboard(f: &mut Frame, a: Rect, app: &App) {
    let a = if let Some(s) = app.active.as_ref().filter(|_| a.height >= 21) {
        let [info, rest] = Layout::vertical([Constraint::Length(5), Constraint::Fill(1)]).areas(a);
        let r = panel(
            f,
            info,
            format!(
                "Active  /  {}  ·  {}",
                s.profile(),
                if s.failsafe { "Failsafe" } else { "Background" }
            ),
            MINT,
        );
        let temp = s.temp.map_or("—".to_owned(), |n| format!("{n}°C"));
        line(
            f,
            r,
            0,
            format!(
                "Input {temp}   State {}   Poll {}s   ↑{}s ↓{}s",
                s.state, s.prefs.control, s.prefs.rise, s.prefs.cooldown
            )
            .fg(TEXT),
        );
        line(f, r, 1, s.thresholds().fg(MAUVE));
        line(
            f,
            r,
            2,
            if s.rejected {
                "Reload rejected. Previous curve retained.".fg(RED)
            } else if !s.same_folder() {
                "Different working folder. C for details.".fg(GOLD)
            } else if s.failsafe {
                "Protective state 3 requested".fg(RED)
            } else if s.left > 0 {
                s.timer().fg(GOLD)
            } else {
                s.curve.summary().fg(MUTED)
            },
        );
        rest
    } else {
        a
    };
    let tall = a.height >= 21;
    let [top, middle, bottom] = Layout::vertical([
        Constraint::Length(if tall { 6 } else { 5 }),
        Constraint::Fill(1),
        Constraint::Length(if tall { 6 } else { 5 }),
    ])
    .areas(a);
    let cards = Layout::horizontal([Constraint::Fill(1); 2])
        .spacing(1)
        .split(top);
    for (i, (name, c)) in [("CPU", BLUE), ("GPU", MAUVE)].into_iter().enumerate() {
        let hw = [app.current.hw.cpu, app.current.hw.gpu][i];
        let source = if app.preview {
            "Demo"
        } else if hw.is_some() {
            if i == 0 {
                "HWiNFO Tctl/Tdie"
            } else {
                "HWiNFO"
            }
        } else {
            if app.current.awcc {
                "Dell AWCC"
            } else {
                "Dell SMM"
            }
        };
        let r = panel(f, cards[i], format!("{name}  /  {source}"), c);
        let t = app.current.hottest(i as u8 + 1);
        let value = hw.map_or_else(
            || t.map_or("—".to_owned(), |v| format!("{v}°C")),
            |v| format!("{v:.1}°C"),
        );
        let y = if tall { 1 } else { 0 };
        line(
            f,
            r,
            y,
            Line::from(vec![
                value.fg(t.map_or(MUTED, |v| heat(v, c))).bold(),
                "   Current".fg(MUTED),
            ]),
        );
        let bars = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
        let spark: String = app
            .history
            .iter()
            .rev()
            .take((r.width as usize - 19).min(app.settings.window))
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .map(|row| row[i].map_or(' ', |v| bars[(v.saturating_sub(30) / 8).min(7) as usize]))
            .collect();
        line(f, r, y, Line::from(spark).right_aligned().fg(c));
        let values = app
            .history
            .iter()
            .rev()
            .take(app.settings.window)
            .filter_map(|row| row[i]);
        if let (Some(lo), Some(hi)) = (values.clone().min(), values.max()) {
            line(
                f,
                r,
                y + 2,
                Line::from(vec![
                    "Low  ".fg(MUTED),
                    format!("{lo}°C").fg(TEXT),
                    "     High  ".fg(MUTED),
                    format!("{hi}°C").fg(TEXT),
                ]),
            );
        }
    }
    let graph = panel(
        f,
        middle,
        format!(
            "Temperature  /  {} samples  ·  {}s",
            app.settings.window, app.settings.monitor
        ),
        TEXT,
    );
    if let Some(err) = &app.error {
        f.render_widget(
            Paragraph::new(err.as_str())
                .wrap(Default::default())
                .fg(RED),
            graph,
        );
    } else if app.history.is_empty() {
        line(f, graph, 0, "Connecting to Dell WMI…".fg(MUTED));
    } else if app.current.hottest(1).is_none() && app.current.hottest(2).is_none() {
        line(
            f,
            graph,
            0,
            "No valid CPU or GPU readings. Check Sensors.".fg(GOLD),
        );
    } else {
        history(f, graph, app);
    }
    let r = panel(
        f,
        bottom,
        if app.current.awcc {
            "Fan speed  /  AWCC RPM"
        } else {
            "Fan speed  /  RPM"
        },
        MINT,
    );
    for i in 0..2 {
        let y = i as u16 * 2 + u16::from(tall);
        let [name, bar, reading] = Layout::horizontal([
            Constraint::Length(9),
            Constraint::Fill(1),
            Constraint::Length(17),
        ])
        .areas(Rect::new(r.x, r.y + y, r.width, 1));
        line(
            f,
            name,
            0,
            if app.current.awcc {
                ["CPU 50", "GPU 51"][i].to_owned()
            } else {
                format!("Fan {i}")
            }
            .fg(TEXT)
            .bold(),
        );
        let rpm = app.current.rpm[i];
        let max = app.current.nominal[i];
        if let (Some(v), Some(m)) = (rpm, max) {
            f.render_widget(
                Gauge::default()
                    .ratio((v as f64 / m as f64).min(1.))
                    .gauge_style(Style::new().fg(MINT).bg(EDGE))
                    .label("")
                    .use_unicode(true),
                bar,
            );
        } else {
            line(f, bar, 0, "Scale unavailable".fg(MUTED));
        }
        let fmt = |v: Option<u16>| v.map_or("—".into(), |n| n.to_string());
        line(
            f,
            reading,
            0,
            Line::from(vec![
                fmt(rpm).fg(TEXT).bold(),
                format!(" / {}", fmt(max)).fg(MUTED),
            ])
            .right_aligned(),
        );
    }
}
fn history(f: &mut Frame, a: Rect, app: &App) {
    let [axis, plot] = Layout::horizontal([Constraint::Length(5), Constraint::Fill(1)]).areas(a);
    let rows: Vec<_> = app.history.iter().rev().take(app.settings.window).collect();
    let mut bounds = (30u8, 90u8);
    for t in rows.iter().flat_map(|row| row.iter().flatten()) {
        bounds = (bounds.0.min(*t), bounds.1.max(*t));
    }
    let (lo, hi) = (bounds.0 as f64, bounds.1 as f64);
    for (y, v) in [
        (0, hi),
        ((a.height - 1) / 2, (hi + lo) / 2.),
        (a.height - 1, lo),
    ] {
        line(f, axis, y, format!("{v:.0}°").fg(MUTED));
    }
    let end = (app.settings.window - 1) as f64;
    let canvas = Canvas::default()
        .background_color(PANEL)
        .x_bounds([0., end])
        .y_bounds([lo, hi])
        .paint(|ctx| {
            for y in [lo, (lo + hi) / 2., hi] {
                ctx.draw(&Stroke {
                    x1: 0.,
                    x2: end,
                    y1: y,
                    y2: y,
                    color: EDGE,
                });
            }
            ctx.layer();
            for (i, color) in [BLUE, MAUVE].into_iter().enumerate() {
                for (n, row) in rows.iter().enumerate() {
                    let x = end - n as f64;
                    if let Some(v) = row[i] {
                        let y = v as f64;
                        ctx.draw(&Points {
                            coords: &[(x, y)],
                            color,
                        });
                        if let Some(next) = rows.get(n + 1).and_then(|r| r[i]) {
                            ctx.draw(&Stroke {
                                x1: x,
                                y1: y,
                                x2: x - 1.,
                                y2: next as f64,
                                color,
                            });
                        }
                    }
                }
            }
        });
    f.render_widget(canvas, plot);
}
fn sensors(f: &mut Frame, a: Rect, app: &App) {
    let r = panel(f, a, "Sensors  /  Session ranges", MINT);
    if let Some(e) = &app.error {
        f.render_widget(
            Paragraph::new(e.as_str()).fg(RED).wrap(Default::default()),
            r,
        );
        return;
    }
    line(
        f,
        r,
        0,
        "ID     Sensor           Current       Low       High".fg(MUTED),
    );
    if app.current.sensors.is_empty() {
        line(
            f,
            r,
            2,
            "No Dell readings. Check administrator access.".fg(GOLD),
        );
    }
    if !app.preview {
        line(
            f,
            r,
            1,
            (if app.current.awcc {
                "Dell AWCC"
            } else {
                "Dell SMM"
            })
            .fg(GOLD),
        );
        line(
            f,
            r,
            r.height - 2,
            format!(
                "Tctl/Tdie {}  GPU {}  iGPU {}",
                crate::hwinfo::format_temp(app.current.hw.cpu),
                crate::hwinfo::format_temp(app.current.hw.gpu),
                crate::hwinfo::format_temp(app.current.hw.igpu)
            )
            .fg(MINT),
        );
        if app.current.hw.cpu.is_none() {
            line(
                f,
                r,
                r.height - 1,
                (if app.current.awcc {
                    "AWCC active. HWiNFO optional for monitoring."
                } else {
                    "Tctl/Tdie missing. Check Shared Memory Support."
                })
                .fg(MUTED),
            );
        }
    }
    for (n, &(id, k, t)) in app.current.sensors.iter().enumerate() {
        let mut parts = vec![format!("{id:<7}{:<17}", label(k)).fg(TEXT)];
        if valid(t) {
            let (lo, hi) = app.extrema[&(id, k)];
            parts.push(format!("{t:>3}°C").fg(heat(t, MINT)));
            parts.push(format!("       {lo:>3}°C      {hi:>3}°C").fg(TEXT));
        } else {
            parts.push(format!("{t}°C   ignored").fg(GOLD));
        }
        line(f, r, n as u16 + 2, Line::from(parts));
    }
}
fn curve(f: &mut Frame, a: Rect, app: &App) {
    let ed = &app.editor;
    let Ok(data) = &ed.draft else {
        if let Err(e) = &ed.draft {
            f.render_widget(
                Paragraph::new(e.as_str()).wrap(Default::default()).fg(RED),
                a,
            );
        }
        return;
    };
    let mode = if ed.dirty {
        "Unsaved draft"
    } else if app.preview {
        "Next run"
    } else if let Some(s) = &app.active {
        if s.same_folder() && s.curve.same_steps(data) {
            "Active"
        } else {
            "Differs from active"
        }
    } else {
        "Saved"
    };
    let r = panel(f, a, format!("{}  /  {mode}", data.profile()), MAUVE);
    let width = (r.width - 4) as usize;
    let end = 100usize;
    let mut rows = vec![vec![' '; width]; 7];
    let mut previous = 6 - 2 * data.lookup(0) as usize;
    for x in 0..width {
        let t = (x * end / (width - 1)) as u8;
        let y = 6 - 2 * data.lookup(t) as usize;
        rows[y][x] = '─';
        if previous != y {
            rows[previous][x] = if previous > y { '╯' } else { '╮' };
            rows[y][x] = if previous > y { '╭' } else { '╰' };
            for row in &mut rows[previous.min(y) + 1..previous.max(y)] {
                row[x] = '│';
            }
        }
        previous = y;
    }
    let selected = &data.points[ed.row];
    let marker = (selected.temp as usize * (width - 1))
        .div_ceil(end)
        .min(width - 1);
    rows[6 - 2 * selected.state as usize][marker] = '◆';
    for (i, row) in rows.iter().enumerate() {
        let state = if i % 2 == 0 {
            (3 - i / 2).to_string()
        } else {
            " ".into()
        };
        line(
            f,
            r,
            i as u16,
            format!("{state}   {}", row.iter().collect::<String>()).fg(MAUVE),
        );
    }
    line(f, r, 7, "    0°C".fg(MUTED));
    line(
        f,
        r,
        7,
        Line::from(format!("{end}°C")).right_aligned().fg(MUTED),
    );

    let start = if r.height >= 16 { 9 } else { 8 };
    line(
        f,
        r,
        start,
        "    Rise at       State      Gap        Drop below".fg(MUTED),
    );
    let count = (r.height - start - 2) as usize;
    let offset = (ed.row + 1).saturating_sub(count);
    for (i, p) in data.points.iter().enumerate().skip(offset).take(count) {
        let active = i == ed.row;
        let mut spans = vec![if active {
            " ›  ".fg(MINT)
        } else {
            "    ".into()
        }];
        let fields = [
            format!("{:<14}", format!("{}°C", p.temp)),
            format!(
                "{:<11}",
                if p.state == 0 {
                    "0 OFF".into()
                } else {
                    p.state.to_string()
                }
            ),
            format!(
                "{:<11}",
                if i == 0 {
                    "—".into()
                } else {
                    format!("{}°C", p.gap)
                }
            ),
        ];
        for (j, field) in fields.into_iter().enumerate() {
            spans.push(if active && ed.column == j {
                field.bg(MAUVE).fg(BASE).bold()
            } else if j == 1 && p.state == 0 {
                field.fg(GOLD)
            } else {
                field.fg(TEXT)
            });
        }
        spans.push(if i > 0 && data.points[i - 1].state == p.state {
            "Same state".fg(GOLD)
        } else if i == 0 {
            "Base".fg(MUTED)
        } else {
            format!("{}°C", p.temp.saturating_sub(p.gap)).fg(BLUE)
        });
        line(f, r, start + 1 + (i - offset) as u16, Line::from(spans));
    }
    let msg = if !ed.status.is_empty() {
        ed.status.clone().fg(GOLD)
    } else if let Err(e) = data.validate() {
        e.fg(RED)
    } else {
        format!("4 states (0–3)   ·   State 3 forced at {HARD_MAX}°C").fg(MINT)
    };
    line(f, r, r.height - 1, msg);
}
fn settings(f: &mut Frame, a: Rect, app: &App) {
    let p = app.settings;
    let r = panel(
        f,
        a,
        if app.settings_dirty() {
            "Settings  /  Unsaved"
        } else {
            "Settings  /  fanctl.settings"
        },
        MINT,
    );
    let options = [
        (
            "Dashboard interval",
            format!("{} s", p.monitor),
            "Live now   ·   1 / 2 / 3 / 5 seconds",
        ),
        (
            "Chart history",
            format!("{} samples", p.window),
            "Live now   ·   16 / 31 / 61 samples",
        ),
        (
            "Controller interval",
            format!("{} s", p.control),
            "Save to apply   ·   1 / 2 seconds",
        ),
        (
            "Step-down delay",
            format!("{} s", p.cooldown),
            "0–120 s  ·  Enter to type  ·  0 disables delay",
        ),
        (
            "Step-up delay",
            format!("{} s", p.rise),
            "0–10 s  ·  Enter to type  ·  Max immediate",
        ),
    ];
    for (i, (label, value, help)) in options.iter().enumerate() {
        let y = i as u16 * (if r.height >= 18 { 3 } else { 2 });
        let active = app.setting == i;
        let text = format!(
            " {}  {label:<23} ‹ {value:^12} › ",
            if active { "›" } else { " " }
        );
        line(
            f,
            r,
            y,
            if active {
                text.bg(MAUVE).fg(BASE).bold()
            } else {
                text.fg(TEXT)
            },
        );
        line(f, r, y + 1, format!("    {help}").fg(MUTED));
    }
    line(
        f,
        r,
        r.height - 2,
        "S saves to fanctl.settings in the working directory.".fg(MINT),
    );
    line(f, r, r.height - 1, app.status.clone().fg(GOLD));
}
fn help(f: &mut Frame, r: Rect, page: usize, preview: bool) {
    let (title, rows, tip) = match page {
        0 => (
            "Dashboard",
            [
                ("Tab / 1–4", "Switch tabs. Shift+Tab goes back."),
                ("C", "Check the running curve, folder and timers."),
                ("State", "Both fans get one request. Check actual RPM."),
                ("Q / Esc", "Choose to keep running, stop or cancel."),
                ("Stop", "Request the active Dell profile. Check RPM."),
            ],
            "Closing the terminal leaves background control running.",
        ),
        1 => (
            "Fan curve",
            [
                ("↑↓ / Enter", "Pick a row. Cycle temperature, state, gap."),
                ("←→ / A / D", "Adjust a value, add a row or delete a row."),
                ("Gap", "70°C with a 5°C gap holds down to 65°C."),
                ("N / P", "Save a named copy or load one as a draft."),
                ("S / R", "Save this tab or discard edits and reload."),
            ],
            "State 0 can stop fans. Check C after applying a curve.",
        ),
        2 => (
            "Sensors",
            [
                ("Low / High", "Extremes measured during this session."),
                ("AWCC", "Dell CPU #1 and GPU #6 feed the controller."),
                ("HWiNFO", "Optional. Enable Shared Memory Support."),
                ("C", "See the hottest input used for control."),
                ("Failsafe", "Check sensors and RPM. State 3 requested."),
            ],
            "A dash means unavailable. Zero RPM is a reading.",
        ),
        _ => (
            "Settings",
            [
                ("↑↓ / ←→", "Select a setting and adjust its value."),
                ("Enter", "Type seconds. Enter accepts, Esc cancels."),
                ("Step up", "Ignore short spikes. State 3 skips the wait."),
                ("Step down", "Wait for cooling after crossing the gap."),
                ("S / R", "Save this tab or reload the saved settings."),
            ],
            "Display changes are live. Save to update control.",
        ),
    };
    line(
        f,
        r,
        0,
        format!("{} / 4   {title}", page + 1).fg(MAUVE).bold(),
    );
    for (i, (key, text)) in rows.into_iter().enumerate() {
        line(
            f,
            r,
            2 + i as u16 * 2,
            Line::from(vec![format!("{key:<12}").fg(MINT).bold(), text.fg(TEXT)]),
        );
    }
    line(f, r, 12, tip.fg(GOLD));
    line(
        f,
        r,
        13,
        if preview {
            "Preview simulates readings. Saves still write files."
        } else {
            "Stop fallback is fixed state 2 if Dell is unconfirmed."
        }
        .fg(MUTED),
    );
    line(f, r, 15, "←→ / 1–4 Help page    Esc Back".fg(MINT));
}
fn popup(f: &mut Frame, a: Rect, app: &App) {
    let Some(dialog) = &app.dialog else { return };
    let (title, height) = match dialog {
        Dialog::Help(_) => ("Quick guide", 18),
        Dialog::Exit(_) => ("Exit fanctl", 11),
        Dialog::Delay(_) => ("Set delay", 8),
        Dialog::Name(_) => ("Save a preset", 8),
        Dialog::Library(..) => ("Load preset  /  draft only", 14),
        Dialog::Stopping(_) => ("Stopping controller", 6),
        Dialog::Error(_) => ("Stop unconfirmed", 8),
        Dialog::Details => ("Background controller", 18),
    };
    let width = a
        .width
        .min(if matches!(dialog, Dialog::Details | Dialog::Help(_)) {
            88
        } else {
            58
        });
    let height = a.height.min(height);
    let area = Rect::new(
        a.x + (a.width - width) / 2,
        a.y + (a.height - height) / 2,
        width,
        height,
    );
    f.render_widget(ratatui::widgets::Clear, area);
    let r = panel(f, area, title, MAUVE);
    let choice = |index: usize, i: usize, label: &str| {
        let text = format!(
            " {} {:<width$}",
            if i == index { "›" } else { " " },
            label,
            width = r.width.saturating_sub(3) as usize
        );
        if i == index {
            text.bg(MAUVE).fg(BASE).bold()
        } else {
            text.fg(TEXT)
        }
    };
    match dialog {
        Dialog::Help(page) => help(f, r, *page, app.preview),
        Dialog::Exit(index) => {
            let dirty = app.editor.dirty || app.settings_dirty();
            let mut options = vec![if app.controlling() {
                "Close dashboard and keep curve running"
            } else {
                "Close dashboard"
            }];
            if app.controlling() {
                options.push("Stop and request Dell profile (fallback state 2)");
            }
            options.push("Cancel");
            line(
                f,
                r,
                0,
                if dirty {
                    "Discard unsaved edits on exit".fg(GOLD)
                } else if app.pending.is_some() {
                    "Apply confirmation pending".fg(GOLD)
                } else {
                    "Choose what happens when you leave".fg(MUTED)
                },
            );
            for (i, item) in options.iter().enumerate() {
                line(
                    f,
                    r,
                    2 + 2 * i as u16,
                    choice((*index).min(options.len() - 1), i, item),
                );
            }
            line(f, r, 8, "↑↓ Select   Enter Confirm   Esc Cancel".fg(MINT));
        }
        Dialog::Delay(value) => {
            let (label, max) = if app.setting == 3 {
                ("Step down", crate::settings::MAX_COOLDOWN)
            } else {
                ("Step up", crate::settings::MAX_RISE)
            };
            let invalid = value.parse::<u64>().is_ok_and(|n| n > max);
            line(f, r, 0, format!("{label}   ·   0–{max} seconds").fg(MUTED));
            line(
                f,
                r,
                2,
                format!(" {value}▏ ")
                    .bg(if invalid { RED } else { MAUVE })
                    .fg(BASE),
            );
            line(
                f,
                r,
                4,
                if invalid {
                    "Outside range   Backspace to edit".fg(RED)
                } else {
                    "Enter Stage   S saves from Settings   Esc Cancel".fg(MINT)
                },
            );
        }
        Dialog::Name(name) => {
            line(f, r, 0, "Name  ·  letters, digits, - or _".fg(MUTED));
            line(f, r, 2, format!(" {name}▏ ").bg(MAUVE).fg(BASE));
            line(f, r, 4, "Enter Save copy   Esc Cancel".fg(MINT));
        }
        Dialog::Library(names, index) => {
            let start = (*index + 1).saturating_sub(9);
            for (i, name) in names.iter().enumerate().skip(start).take(9) {
                line(f, r, (i - start) as u16, choice(*index, i, name));
            }
            line(f, r, 10, "↑↓ Select   Enter Load   Esc Cancel".fg(MINT));
        }
        Dialog::Stopping(_) => line(f, r, 1, "Waiting for Dell profile confirmation…".fg(GOLD)),
        Dialog::Error(msg) => f.render_widget(
            Paragraph::new(msg.as_str())
                .wrap(Default::default())
                .fg(RED),
            r,
        ),
        Dialog::Details => {
            if let Some(s) = &app.active {
                line(
                    f,
                    r,
                    0,
                    format!("{}   ·   State {}", s.profile(), s.state)
                        .fg(MINT)
                        .bold(),
                );
                line(
                    f,
                    r,
                    1,
                    format!(
                        "{}   ·   Revision {}",
                        if s.same_folder() {
                            "This folder"
                        } else {
                            "Other folder"
                        },
                        s.revision
                    )
                    .fg(MUTED),
                );
                line(f, r, 2, s.folder.clone().fg(MUTED));
                let temp = s.temp.map_or("missing".to_string(), |v| format!("{v}°C"));
                line(
                    f,
                    r,
                    4,
                    format!("Input {temp}   ·   AWCC + optional HWiNFO").fg(TEXT),
                );
                line(
                    f,
                    r,
                    5,
                    format!(
                        "Poll {}s   Up {}s   Down {}s",
                        s.prefs.control, s.prefs.rise, s.prefs.cooldown
                    )
                    .fg(TEXT),
                );
                line(f, r, 7, s.thresholds().fg(MAUVE));
                if s.left > 0 {
                    line(f, r, 8, s.timer().fg(GOLD));
                }
                line(f, r, 9, "Loaded thresholds  /  °C → state".fg(MUTED));
                let rows = Rect::new(r.x, r.y + 10, r.width, 3);
                f.render_widget(
                    Paragraph::new(s.curve.summary())
                        .wrap(Default::default())
                        .fg(TEXT),
                    rows,
                );
                line(
                    f,
                    r,
                    13,
                    if s.rejected {
                        "Reload failed. Previous configuration active.".fg(RED)
                    } else if s.failsafe {
                        "Failsafe  ·  state 3 requested".fg(RED)
                    } else {
                        "Worker reporting  ·  RPM shown on dashboard".fg(MINT)
                    },
                );
            } else {
                line(
                    f,
                    r,
                    1,
                    if app.preview {
                        "Preview uses simulated readings only.".fg(MUTED)
                    } else if app.controlling() {
                        "No fresh snapshot. Check worker version.".fg(GOLD)
                    } else {
                        app.control.label().fg(MUTED)
                    },
                );
            }
            line(f, r, 15, "Esc Back".fg(MINT));
        }
    }
}

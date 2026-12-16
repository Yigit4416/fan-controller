use super::*;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::backend::TestBackend;

fn render(app: &App, w: u16, h: u16) -> String {
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    t.draw(|f| ui::draw(f, app)).unwrap();
    let b = t.backend().buffer();
    b.content
        .chunks(w as usize)
        .map(|row| row.iter().map(|c| c.symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}
#[test]
fn average_can_be_changed_or_disabled_in_settings() {
    use crate::settings::Settings;
    use KeyCode::*;
    let mut app = App::new(true);
    app.settings = Settings::parse("control_seconds=1").unwrap();
    assert_eq!(app.settings.average, 60);
    app.tab = 3;
    app.setting = 4;
    for key in [Down, Enter, Char('3'), Char('0'), Enter] {
        app.key(key.into());
    }
    assert_eq!(app.settings.average, 30);
    assert!(render(&app, 64, 22).contains("Temperature average"));
    assert_eq!(
        Settings::parse(&app.settings.encode()).unwrap(),
        app.settings
    );
    for key in [Enter, Char('0'), Enter, Left] {
        app.key(key.into());
    }
    assert_eq!(app.settings.average, 0);
    assert!(Settings::parse("average_seconds=121").is_err());
}
#[test]
fn guide_opens_on_current_tab_and_preserves_edits() {
    use KeyCode::*;
    let mut app = App::new(true);
    app.tab = 1;
    app.editor.dirty = true;
    assert!(render(&app, 64, 22).contains("? Help"));
    app.key(Char('?').into());
    for title in ["Fan curve", "Sensors", "Settings", "Dashboard"] {
        let screen = render(&app, 64, 22);
        assert!(
            screen.contains(&format!("/ 4   {title}"))
                && screen.contains("Esc Back")
                && screen.contains("Saves still write files."),
            "{screen}"
        );
        app.key(Right.into());
    }
    app.key(Char('4').into());
    assert!(render(&app, 64, 22).contains("Step down"));
    app.key(Esc.into());
    assert!(app.dialog.is_none() && app.editor.dirty && app.tab == 1);
    app.key(F(1).into());
    assert!(render(&app, 80, 24).contains("Quick guide"));
    app.key(F(1).into());
    assert!(app.dialog.is_none());
}
#[test]
fn preview_tabs_and_sizes() {
    let mut app = App::new(true);
    app.original = Ok(None);
    app.settings = Default::default();
    app.editor = editor::Editor::open(Ok(None));
    let mut source = Source::new(true);
    app.update(source.read());
    assert_eq!(app.history.len(), CAP);
    for (tab, title) in ["Fan speed", "Next run", "Session ranges", "Settings  /"]
        .iter()
        .enumerate()
    {
        assert_eq!(app.tab, tab);
        for (w, h) in [(64, 22), (80, 24), (100, 32), (130, 40)] {
            let s = render(&app, w, h);
            assert!(
                s.contains("PREVIEW") && s.contains(title) && s.contains("Quit"),
                "{s}"
            );
        }
        assert!(!app.key(KeyCode::Tab.into()));
    }
    assert_eq!(app.tab, 0);
    assert!(render(&app, 40, 10).contains("Resize"));
    app.key(KeyCode::Left.into());
    app.key(KeyCode::Down.into());
    app.key(KeyCode::Enter.into());
    assert_eq!(app.settings.window, CAP);
    assert!(!app.key(KeyCode::Char('q').into()));
    assert!(render(&app, 80, 24).contains("Discard"));
    assert!(!app.key(KeyCode::Esc.into()));
    assert!(app.dialog.is_none());
    assert!(!app.key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)));
    assert!(app.key(KeyCode::Enter.into()));
}

#[test]
fn hardware_sources_are_separate_and_history_resets() {
    let mut app = App::new(false);
    app.update(Ok(Sample {
        sensors: vec![(0, 1, 56), (1, 2, 45)],
        hw: crate::hwinfo::Temps {
            cpu: Some(83.8),
            gpu: Some(48.3),
            igpu: Some(50.8),
        },
        ..Sample::default()
    }));
    let screen = render(&app, 64, 22);
    assert!(
        screen.contains("83.8°C") && screen.contains("48.3°C") && screen.contains("Tctl/Tdie"),
        "{screen}"
    );
    app.tab = 2;
    let screen = render(&app, 80, 24);
    assert!(
        screen.contains("56°C") && screen.contains("50.8°C"),
        "{screen}"
    );
    app.update(Ok(Sample {
        sensors: vec![(0, 1, 56)],
        ..Sample::default()
    }));
    assert_eq!(app.history.len(), 1);
    assert_eq!(app.history[0], [Some(56), None]);
}
#[test]
fn missing_data_never_displays_stale_readings() {
    let mut app = App::new(false);
    app.update(Ok(Sample {
        sensors: vec![(0, 1, 61), (1, 1, 77), (2, 2, 255)],
        rpm: [Some(1234), None],
        ..Sample::default()
    }));
    assert_eq!(app.history.back(), Some(&[Some(77), None]));
    app.update(Err("access denied".into()));
    let s = render(&app, 80, 24);
    assert!(s.contains("access denied") && !s.contains("1234"));
    assert_eq!(app.history.back(), Some(&[None, None]));
}

#[test]
fn curve_view_handles_invalid_input_and_non_monotonic_steps() {
    let mut app = App::new(true);
    app.key(KeyCode::Char('2').into());
    app.editor = editor::Editor::open(Ok(Some("0 0\n20 3\n55 1\n90 2".into())));
    let s = render(&app, 64, 22);
    assert!(s.contains("cannot fall") && s.contains("╯"), "{s}");
    app.editor.draft = Err("bad line".into());
    assert!(render(&app, 64, 22).contains("bad line"));
}
#[test]
fn keyboard_edits_preview() {
    let mut app = App::new(true);
    app.editor = editor::Editor::open(Ok(None));
    use KeyCode::*;
    for code in [Char('2'), Right, Enter, Enter, Left] {
        app.key(code.into());
    }
    let s = render(&app, 64, 22);
    assert!(
        s.contains("56°C") && s.contains("52°C") && s.contains("Unsaved"),
        "{s}"
    );
    app.key(Char('a').into());
    assert_eq!(app.editor.draft.as_ref().unwrap().points.len(), 5);
    app.key(Delete.into());
    assert_eq!(app.editor.draft.as_ref().unwrap().points.len(), 4);
    app.key(Char('4').into());
    app.settings = Default::default();
    app.key(Left.into());
    assert_eq!(app.settings.monitor, 1);
    app.key(Down.into());
    app.key(Down.into());
    app.key(Left.into());
    assert_eq!(app.settings.control, 1);
    app.key(Down.into());
    app.key(Right.into());
    assert_eq!(app.settings.cooldown, 7);
    assert!(render(&app, 64, 22).contains("Step-down delay"));
    assert_eq!(
        crate::settings::Settings::parse(&app.settings.encode()).unwrap(),
        app.settings
    );
}
#[test]
fn awcc_dashboard_without_hwinfo() {
    let mut app = App::new(false);
    app.update(Ok(Sample {
        awcc: true,
        sensors: vec![(1, 1, 61), (6, 2, 44)],
        rpm: [Some(0); 2],
        nominal: [Some(4700); 2],
        ..Default::default()
    }));
    let screen = render(&app, 80, 24);
    for expected in [
        "CPU  /  Dell AWCC",
        "GPU  /  Dell AWCC",
        "CPU 50",
        "GPU 51",
        "0 / 4700",
        "61°C",
        "44°C",
    ] {
        assert!(screen.contains(expected), "{screen}");
    }
}
#[test]
fn controller_shows_active_data_while_editing_and_exit_is_explicit() {
    use KeyCode::*;
    let mut app = App::new(false);
    app.control = crate::background::Status::Running(1);
    app.editor = editor::Editor::open(Ok(None));
    app.settings = Default::default();
    app.original = Ok(None);
    let mut curve = crate::curve::Curve::parse(None).unwrap();
    curve.set_profile("Work");
    app.active = Some(crate::live::Snapshot {
        pid: 7,
        revision: 2,
        folder: "test".into(),
        curve,
        prefs: app.settings,
        state: 1,
        temp: Some(72),
        mean: Some(71),
        left: 2,
        rejected: false,
        failsafe: false,
        builtin: false,
    });
    for (w, h) in [(64, 22), (96, 30)] {
        let page = render(&app, w, h);
        assert!(page.contains("Work") && page.contains("State 1"), "{page}");
        app.key(Char('c').into());
        let details = render(&app, w, h);
        assert!(
            details.contains("Work")
                && details.contains("Live 72°C")
                && details.contains("60s mean 71°C")
                && details.contains("Step up")
                && details.contains("70°C")
                && details.contains("<50°C"),
            "{details}"
        );
        app.key(Esc.into());
        app.key(Char('q').into());
        let exit = render(&app, w, h);
        assert!(
            exit.contains("keep curve running")
                && exit.contains("Dell profile")
                && exit.contains("Cancel"),
            "{exit}"
        );
        app.key(Up.into());
        assert!(!app.key(Enter.into()));
        assert!(app.dialog.is_none());
    }
    app.key(Char('q').into());
    assert!(app.key(Enter.into()));
}
#[test]
fn delay_entry_validates_stages_and_cancels() {
    use KeyCode::*;
    let mut app = App::new(true);
    app.settings = Default::default();
    app.tab = 3;
    app.setting = 3;
    for key in [Enter, Char('1'), Char('2'), Char('1'), Enter] {
        app.key(key.into());
    }
    assert!(render(&app, 64, 22).contains("Outside range"));
    assert_eq!(app.settings.cooldown, 6);
    for key in [
        Backspace,
        Char('0'),
        Enter,
        Right,
        Down,
        Enter,
        Char('9'),
        Esc,
    ] {
        app.key(key.into());
    }
    assert_eq!(app.settings.cooldown, 120);
    assert_eq!(app.settings.rise, 2);
    for key in [Enter, Char('1'), Char('0'), Enter, Right] {
        app.key(key.into());
    }
    assert_eq!(app.settings.rise, 10);
    assert_eq!(app.tab, 3);
    assert_eq!(
        crate::settings::Settings::parse(&app.settings.encode()).unwrap(),
        app.settings
    );
    assert!(crate::settings::Settings::parse("cooldown_seconds=121").is_err());
    assert!(crate::settings::Settings::parse("rise_seconds=11").is_err());
    for key in [Enter, Char('0'), Enter, Left] {
        app.key(key.into());
    }
    assert_eq!(app.settings.rise, 0);
}
#[test]
fn delay_settings_are_editable() {
    let mut app = App::new(true);
    app.settings = Default::default();
    app.tab = 3;
    app.setting = 4;
    app.key(KeyCode::Right.into());
    assert_eq!(app.settings.rise, 3);
    assert!(render(&app, 64, 22).contains("Step-up delay"));
}

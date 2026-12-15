use super::model::App;
use crate::{
    curve::{self, Curve, Point, HARD_MAX, HYST},
    settings::{self, Settings},
};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

pub struct Editor {
    pub draft: Result<Curve, String>,
    original: Option<String>,
    pub row: usize,
    pub column: usize,
    pub dirty: bool,
    pub status: String,
}
impl Editor {
    pub fn load() -> Self {
        Self::open(settings::read(curve::DEFAULT_PATH))
    }
    pub fn open(raw: Result<Option<String>, String>) -> Self {
        let draft = raw
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|text| Curve::parse(text.as_deref()));
        let mut ed = Self {
            draft,
            original: raw.unwrap_or_default(),
            row: 0,
            column: 0,
            dirty: false,
            status: String::new(),
        };
        if ed.draft.as_ref().is_ok_and(|c| c.points.len() > 1) {
            ed.row = 1;
        }
        ed
    }
    fn save(&mut self, path: &str) -> Result<(), String> {
        let c = self.draft.as_ref().map_err(Clone::clone)?;
        c.validate()?;
        if c.points[0].temp != 0 {
            return Err("Start the curve at 0°C".into());
        }
        if c.points.last().unwrap().temp > HARD_MAX {
            return Err(format!("Use thresholds up to {HARD_MAX}°C"));
        }
        let text = c.encode();
        settings::save(path, &self.original, &text)?;
        self.original = Some(text);
        self.dirty = false;
        Ok(())
    }
    fn edit(&mut self, key: KeyCode) {
        use KeyCode::*;
        let Ok(c) = &mut self.draft else { return };
        let rows = &mut c.points;
        let old = rows.clone();
        self.status.clear();
        match key {
            Up => self.row = self.row.saturating_sub(1),
            Down => self.row = (self.row + 1).min(rows.len() - 1),
            Enter => self.column = (self.column + 1) % 3,
            Left | Right | Char('+' | '=' | '-') => {
                let step = if matches!(key, Left | Char('-')) {
                    -1
                } else {
                    1
                };
                let p = &mut rows[self.row];
                match self.column {
                    0 if self.row == 0 => p.temp = 0,
                    0 => p.temp = p.temp.saturating_add_signed(step).clamp(1, HARD_MAX),
                    1 => p.state = p.state.saturating_add_signed(step).min(3),
                    2 if self.row == 0 => return,
                    _ => p.gap = p.gap.saturating_add_signed(step).clamp(1, 10),
                }
            }
            Char('a' | 'A') => {
                let p = &rows[self.row];
                let upper = rows.get(self.row + 1).map_or(HARD_MAX + 1, |q| q.temp);
                if upper.saturating_sub(p.temp) < 2 {
                    self.status = "No space after this step".into();
                    return;
                }
                let new = Point {
                    temp: p.temp + (upper - p.temp) / 2,
                    state: (p.state + 1).min(rows.get(self.row + 1).map_or(3, |q| q.state)),
                    gap: HYST,
                };
                self.row += 1;
                rows.insert(self.row, new);
                self.column = 0;
            }
            Delete | Char('d' | 'D') if self.row > 0 => {
                rows.remove(self.row);
                self.row -= 1;
            }
            _ => {}
        }
        if *rows != old {
            c.set_profile(curve::DEFAULT_PATH);
            self.dirty = true;
        }
    }
}
impl App {
    fn save_settings(&mut self) -> Result<(), String> {
        let text = self.settings.encode();
        settings::save(
            settings::PATH,
            self.original.as_ref().map_err(Clone::clone)?,
            &text,
        )?;
        self.original = Ok(Some(text));
        Ok(())
    }
    fn reload_settings(&mut self) -> Result<(), String> {
        let raw = settings::read(settings::PATH)?;
        self.settings = Settings::parse(raw.as_deref().unwrap_or(""))?;
        self.original = Ok(raw);
        Ok(())
    }
    pub fn settings_dirty(&self) -> bool {
        self.original
            .as_ref()
            .ok()
            .and_then(|raw| Settings::parse(raw.as_deref().unwrap_or("")).ok())
            .is_none_or(|p| p != self.settings)
    }
    pub fn key(&mut self, k: KeyEvent) -> bool {
        use KeyCode::*;
        let quit = matches!(k.code, Char('q' | 'Q') | Esc)
            || matches!(k.code, Char('c' | 'C')) && k.modifiers.contains(KeyModifiers::CONTROL);
        use super::actions::Dialog;
        if self.dialog.is_some() {
            return self.dialog_key(k.code);
        }
        if quit {
            self.dialog = Some(Dialog::Exit(0));
            return false;
        }
        if matches!(k.code, Char('?') | F(1)) {
            self.dialog = Some(Dialog::Help(self.tab));
            return false;
        }
        if matches!(self.tab, 1 | 3) {
            self.notice.clear();
        }
        match k.code {
            Char('c' | 'C') => self.dialog = Some(Dialog::Details),
            Char('n' | 'N') if self.tab == 1 => self.dialog = Some(Dialog::Name(String::new())),
            Char('p' | 'P') if self.tab == 1 => self.presets(),
            Char(n @ '1'..='4') => self.tab = n as usize - '1' as usize,
            Tab => self.tab = (self.tab + 1) % 4,
            BackTab => self.tab = (self.tab + 3) % 4,
            Char('r' | 'R') if self.tab == 1 => self.editor = Editor::load(),
            Char('s' | 'S') if self.tab == 1 => {
                self.editor.status = match self.editor.save(curve::DEFAULT_PATH) {
                    Ok(()) => self.request_apply(),
                    Err(e) => e,
                };
            }
            _ if self.tab == 1 => self.editor.edit(k.code),
            _ if self.tab == 3 => {
                self.status.clear();
                match k.code {
                    Up => self.setting = self.setting.saturating_sub(1),
                    Down => self.setting = (self.setting + 1).min(4),
                    Enter if self.setting >= 3 => self.dialog = Some(Dialog::Delay(String::new())),
                    Left | Right | Enter | Char('+' | '=' | '-') => self.settings.adjust(
                        self.setting,
                        if matches!(k.code, Left | Char('-')) {
                            -1
                        } else {
                            1
                        },
                    ),
                    Char('s' | 'S') => {
                        self.status = match self.save_settings() {
                            Ok(()) => self.request_apply(),
                            Err(e) => e,
                        }
                    }
                    Char('r' | 'R') => {
                        self.status = self
                            .reload_settings()
                            .err()
                            .unwrap_or("Settings reloaded".into())
                    }
                    _ => {}
                }
            }
            Right => self.tab = (self.tab + 1) % 4,
            Left => self.tab = (self.tab + 3) % 4,
            _ => {}
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn save_and_detect_external_change() {
        let path = std::env::temp_dir().join(format!("fanctl-editor-{}.curve", std::process::id()));
        let path = path.to_str().unwrap();
        let mut ed = Editor::open(Ok(None));
        ed.edit(KeyCode::Right);
        ed.edit(KeyCode::Enter);
        ed.edit(KeyCode::Enter);
        ed.edit(KeyCode::Right);
        ed.save(path).unwrap();
        assert_eq!(
            curve::load_curve(path).unwrap().0,
            ed.draft.clone().unwrap()
        );
        std::fs::write(path, "0 2").unwrap();
        assert!(ed.save(path).is_err());
        assert_eq!(std::fs::read_to_string(path).unwrap(), "0 2");
        std::fs::remove_file(path).unwrap();
    }
}

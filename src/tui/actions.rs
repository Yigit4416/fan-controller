use super::model::App;
use crate::{
    background::{self, Status},
    curve::Curve,
    live::Snapshot,
    settings::Settings,
};
use crossterm::event::KeyCode;
use std::{fs, io::Write, path::Path, sync::mpsc, time::Instant};

pub enum Dialog {
    Help(usize),
    Details,
    Exit(usize),
    Name(String),
    Delay(String),
    Library(Vec<String>, usize),
    Stopping(mpsc::Receiver<Result<&'static str, String>>),
    Error(String),
}
pub struct Pending {
    pid: u32,
    revision: u64,
    requested: Instant,
    curve: Curve,
    settings: Settings,
}
impl Pending {
    fn result(&self, snapshot: Option<&Snapshot>) -> Option<&'static str> {
        if let Some(s) = snapshot {
            if s.pid != self.pid {
                return Some("Controller restarted. Check active curve.");
            }
            if s.revision > self.revision {
                return Some(if s.rejected {
                    "Reload rejected. Previous settings retained."
                } else if !s.same_folder()
                    || !s.curve.same_steps(&self.curve)
                    || s.prefs != self.settings
                {
                    "Different configuration active. Check controller."
                } else {
                    "Applied to background controller"
                });
            }
        }
        (self.requested.elapsed().as_secs() >= 10)
            .then_some("Saved. No worker confirmation. Check controller.")
    }
}
const DIR: &str = "profiles";
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 24
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}
fn library() -> Result<Vec<String>, String> {
    if !Path::new(DIR).exists() {
        return Ok(vec![]);
    }
    let mut names: Vec<_> = fs::read_dir(DIR)
        .map_err(|e| e.to_string())?
        .flatten()
        .filter_map(|entry| {
            if !entry.file_type().ok()?.is_file() {
                return None;
            }
            let file = entry.file_name();
            let name = file.to_str()?.strip_suffix(".curve")?;
            valid_name(name).then(|| name.to_owned())
        })
        .collect();
    names.sort();
    Ok(names)
}
fn save_copy(dir: &Path, name: &str, curve: &Curve) -> Result<Curve, String> {
    if !valid_name(name) {
        return Err("Use 1–24 letters, numbers, _ or -".into());
    }
    curve.validate()?;
    let mut copy = curve.clone();
    copy.set_profile(name);
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut file = fs::File::create_new(dir.join(format!("{name}.curve"))).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            "Name taken. Choose another preset name.".into()
        } else {
            e.to_string()
        }
    })?;
    file.write_all(copy.encode().as_bytes())
        .and_then(|_| file.sync_all())
        .map_err(|e| e.to_string())?;
    Ok(copy)
}
impl App {
    pub fn controlling(&self) -> bool {
        !self.preview
            && matches!(
                self.control,
                Status::Running(_) | Status::Failsafe | Status::Starting
            )
    }
    pub fn request_apply(&mut self) -> String {
        self.pending = None;
        self.notice.clear();
        if self.preview {
            return "Saved to disk. Preview does not reload the worker.".into();
        }
        let before = Snapshot::read();
        let expected = crate::controller::configuration();
        match background::reload() {
            Ok(true) => {
                let Ok((curve, settings)) = expected else {
                    return "Saved. Check both files for invalid settings.".into();
                };
                let Some(s) = before else {
                    return "Saved. Reload sent, confirmation unavailable.".into();
                };
                self.pending = Some(Pending {
                    pid: s.pid,
                    revision: s.revision,
                    requested: Instant::now(),
                    curve,
                    settings,
                });
                String::new()
            }
            Ok(false) if self.controlling() => {
                "Saved locally. Worker uses a different folder.".into()
            }
            Ok(false) => "Saved for the next start in this folder.".into(),
            Err(e) => format!("Saved. Reload failed: {e}"),
        }
    }
    pub fn refresh(&mut self) {
        self.active = if self.controlling() {
            Snapshot::read()
        } else {
            None
        };
        if let Some(p) = &self.pending {
            let result = if self.controlling() {
                p.result(self.active.as_ref())
            } else {
                Some("Worker stopped. Apply unconfirmed.")
            };
            if let Some(msg) = result {
                self.notice = msg.into();
                self.pending = None;
            }
        }
    }
    pub fn presets(&mut self) {
        if self.editor.dirty {
            self.editor.status = "Save or reload your edits before switching.".into();
            return;
        }
        match library() {
            Ok(v) if v.is_empty() => {
                self.editor.status = "No presets yet. N saves a named copy.".into()
            }
            Ok(v) => self.dialog = Some(Dialog::Library(v, 0)),
            Err(e) => self.editor.status = e,
        }
    }
    pub fn dialog_key(&mut self, key: KeyCode) -> bool {
        use KeyCode::*;
        let Some(dialog) = self.dialog.take() else {
            return false;
        };
        self.dialog = match dialog {
            Dialog::Help(page) => match key {
                Right | Tab => Some(Dialog::Help((page + 1) % 4)),
                Left | BackTab => Some(Dialog::Help((page + 3) % 4)),
                Char(n @ '1'..='4') => Some(Dialog::Help(n as usize - '1' as usize)),
                Esc | Enter | Char('?' | 'q' | 'Q') | F(1) => None,
                _ => Some(Dialog::Help(page)),
            },
            Dialog::Exit(mut index) => {
                let last = if self.controlling() { 2 } else { 1 };
                index = index.min(last);
                match key {
                    Esc | Char('q' | 'Q') => None,
                    Enter if index == 0 => return true,
                    Enter if index == last => None,
                    Enter => {
                        let (tx, rx) = mpsc::channel();
                        std::thread::spawn(move || {
                            let _ = tx.send(background::stop());
                        });
                        Some(Dialog::Stopping(rx))
                    }
                    Up | BackTab => Some(Dialog::Exit(if index == 0 { last } else { index - 1 })),
                    Down | Tab => Some(Dialog::Exit((index + 1) % (last + 1))),
                    _ => Some(Dialog::Exit(index)),
                }
            }
            Dialog::Delay(mut value) => match key {
                Esc => None,
                Enter => {
                    let (field, max) = match self.setting {
                        3 => (&mut self.settings.cooldown, crate::settings::MAX_COOLDOWN),
                        4 => (&mut self.settings.rise, crate::settings::MAX_RISE),
                        _ => (&mut self.settings.average, crate::settings::MAX_AVERAGE),
                    };
                    if let Ok(n) = value.parse::<u64>() {
                        if n <= max {
                            *field = n;
                            return false;
                        }
                    }
                    Some(Dialog::Delay(value))
                }
                _ => {
                    match key {
                        Char(c) if c.is_ascii_digit() && value.len() < 3 => value.push(c),
                        Backspace => {
                            value.pop();
                        }
                        _ => {}
                    }
                    Some(Dialog::Delay(value))
                }
            },
            Dialog::Name(mut name) => match key {
                Esc => None,
                Enter => {
                    let result = self
                        .editor
                        .draft
                        .as_ref()
                        .map_err(Clone::clone)
                        .and_then(|c| save_copy(Path::new(DIR), &name, c));
                    match result {
                        Ok(copy) => {
                            self.editor.draft = Ok(copy);
                            self.editor.dirty = true;
                            self.editor.status =
                                "Preset saved. S applies this copy to fanctl.curve.".into();
                        }
                        Err(e) => self.editor.status = e,
                    }
                    None
                }
                _ => {
                    match key {
                        Char(c)
                            if name.len() < 24
                                && (c.is_ascii_alphanumeric() || c == '-' || c == '_') =>
                        {
                            name.push(c)
                        }
                        Backspace => {
                            name.pop();
                        }
                        _ => {}
                    }
                    Some(Dialog::Name(name))
                }
            },
            Dialog::Library(names, mut i) => match key {
                Esc => None,
                Enter => {
                    let name = &names[i];
                    match fs::read_to_string(format!("{DIR}/{name}.curve"))
                        .map_err(|e| e.to_string())
                        .and_then(|text| Curve::parse(Some(&text)))
                    {
                        Ok(mut c) => {
                            c.set_profile(name);
                            self.editor.row = 0;
                            self.editor.column = 0;
                            self.editor.draft = Ok(c);
                            self.editor.dirty = true;
                            self.editor.status =
                                "Preset loaded as draft. S applies, R discards.".into();
                        }
                        Err(e) => self.editor.status = e,
                    }
                    None
                }
                _ => {
                    match key {
                        Up => i = i.saturating_sub(1),
                        Down => i = (i + 1).min(names.len() - 1),
                        _ => {}
                    }
                    Some(Dialog::Library(names, i))
                }
            },
            Dialog::Error(_) | Dialog::Details => None,
            Dialog::Stopping(rx) => Some(Dialog::Stopping(rx)),
        };
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preset_copies_never_overwrite() {
        let dir = std::env::temp_dir().join(format!("fanctl-profiles-{}", std::process::id()));
        let c = Curve::parse(None).unwrap();
        assert!(save_copy(&dir, "../bad", &c).is_err());
        let copy = save_copy(&dir, "Work", &c).unwrap();
        assert_eq!(copy.profile(), "Work");
        assert!(save_copy(&dir, "Work", &c).is_err());
        let file = dir.join("Work.curve");
        assert_eq!(
            Curve::parse(Some(&fs::read_to_string(&file).unwrap())).unwrap(),
            copy
        );
        fs::remove_file(file).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
#[cfg(test)]
#[test]
fn matching_revision_required_for_confirmation() {
    let prefs = Settings::default();
    let curve = Curve::parse(None).unwrap();
    let p = Pending {
        pid: 1,
        revision: 4,
        requested: Instant::now(),
        curve: curve.clone(),
        settings: prefs,
    };
    let mut s = Snapshot {
        pid: 1,
        revision: 4,
        folder: std::env::current_dir().unwrap().display().to_string(),
        curve,
        prefs,
        state: 1,
        temp: Some(60),
        mean: Some(60),
        left: 0,
        rejected: false,
        failsafe: false,
        builtin: false,
    };
    assert_eq!(p.result(Some(&s)), None);
    s.revision += 1;
    assert_eq!(p.result(Some(&s)), Some("Applied to background controller"));
    s.rejected = true;
    assert!(p.result(Some(&s)).unwrap().contains("rejected"));
    s.rejected = false;
    s.prefs.rise = 5;
    assert!(p.result(Some(&s)).unwrap().contains("Different"));
}

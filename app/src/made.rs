use std::path::{Path, PathBuf};

use crate::effects::script::{Effect, Fault, TEXT_LONGEST, clean_name};

pub const CODE: &str = "RUSTIFY-FX-1:";
const MOST: usize = 24;

pub struct Made {
    pub id: u64,
    pub text: String,
    pub effect: Result<Effect, Fault>,
    pub on: bool,
    file: PathBuf,
}

impl Made {
    pub fn name(&self) -> &str {
        self.effect.as_ref().map_or_else(|_| self.file.file_stem().and_then(|s| s.to_str()).unwrap_or_default(), |e| &e.name)
    }

    pub fn code(&self) -> Option<String> {
        self.effect.as_ref().ok().map(|_| crate::share::pack(CODE, self.text.as_bytes()))
    }

    pub fn write(&mut self, text: String) {
        self.effect = Effect::read(&text);
        self.text = text;
        let _ = std::fs::write(&self.file, &self.text);
    }

    pub fn delete(self) {
        let _ = std::fs::remove_file(self.file);
    }
}

pub fn folder(name: &str) -> Option<PathBuf> {
    crate::system::app_dir().map(|d| d.join(name))
}

pub fn file_id(file: &Path) -> u64 {
    let name = file.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
    name.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
}

pub fn free_file(dir: &Path, name: &str, kind: &str) -> PathBuf {
    let plain: String = name.chars().map(|c| if c.is_alphanumeric() || " -_".contains(c) { c } else { ' ' }).collect();
    let plain = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    let plain = if plain.is_empty() { "Untitled" } else { &plain };
    let numbered = |n: usize| dir.join(if n == 1 { format!("{plain}.{kind}") } else { format!("{plain} {n}.{kind}") });
    (1..).map(numbered).find(|f| !f.exists()).unwrap_or_else(|| numbered(1))
}

pub fn files(dir: &Path, kind: &str) -> Vec<PathBuf> {
    let found = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path());
    let mut found: Vec<PathBuf> = found.filter(|p| p.extension().is_some_and(|e| e == kind)).collect();
    found.sort();
    found
}

pub fn look(dir: &Path, known: &mut Vec<Made>) -> bool {
    let mut changed = false;
    let files: Vec<PathBuf> = files(dir, "txt").into_iter().take(MOST).collect();
    let before = known.len();
    known.retain(|m| files.contains(&m.file));
    changed |= known.len() != before;
    for file in files {
        let small = std::fs::metadata(&file).is_ok_and(|m| m.len() <= 2 * TEXT_LONGEST as u64);
        let Some(text) = small.then(|| std::fs::read_to_string(&file).ok()).flatten() else { continue };
        match known.iter_mut().find(|m| m.file == file) {
            Some(m) if m.text == text => continue,
            Some(m) => (m.effect, m.text) = (Effect::read(&text), text),
            None => known.push(Made { id: file_id(&file), effect: Effect::read(&text), text, on: false, file }),
        }
        changed = true;
    }
    known.sort_by(|a, b| a.file.cmp(&b.file));
    changed
}

pub fn add(dir: &Path, known: &mut Vec<Made>, name: &str, text: &str) -> Option<u64> {
    if known.len() >= MOST || std::fs::create_dir_all(dir).is_err() {
        return None;
    }
    let file = free_file(dir, &clean_name(name), "txt");
    std::fs::write(&file, text).ok()?;
    look(dir, known);
    Some(file_id(&file))
}

pub fn read_code(text: &str) -> Option<(String, String)> {
    let text = String::from_utf8(crate::share::unpack(CODE, text)?).ok()?;
    Effect::read(&text).ok().map(|e| (e.name, text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effects_live_in_files_and_follow_them() {
        let dir = std::env::temp_dir().join(format!("rustify-test-made-{}", std::process::id()));
        let mut known = Vec::new();
        assert!(!look(&dir, &mut known), "no folder is fine");
        let id = add(&dir, &mut known, "Old radio?", "name Old radio?\ncrush 0.3\n").unwrap();
        let again = add(&dir, &mut known, "Old radio?", "name Old radio?\ncrush 0.5\n").unwrap();
        assert_ne!(id, again);
        assert!(dir.join("Old radio.txt").is_file() && dir.join("Old radio 2.txt").is_file());
        known.iter_mut().filter(|m| m.id == id).for_each(|m| m.on = true);
        std::fs::write(dir.join("Old radio.txt"), "name Old radio\ncrush loud").unwrap();
        assert!(look(&dir, &mut known) && !look(&dir, &mut known));
        let first = known.iter().find(|m| m.id == id).unwrap();
        assert_eq!((first.effect.as_ref().unwrap_err().line, first.on, first.name(), first.code()), (1, true, "Old radio", None));
        let code = known.iter().find(|m| m.id == again).unwrap().code().unwrap();
        assert!(code.starts_with(CODE) && code.len() < 80, "{code}");
        assert_eq!(read_code(&code).unwrap(), ("Old radio?".to_owned(), "name Old radio?\ncrush 0.5\n".to_owned()));
        assert_eq!(read_code(&crate::share::pack(CODE, b"run a.exe")), None);
        known.remove(0).delete();
        look(&dir, &mut known);
        assert_eq!(known.len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

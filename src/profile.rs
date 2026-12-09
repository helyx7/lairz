//! Profiles: up to `MAX` saved setups, each with its own look (logo word,
//! title, gradient theme, art), its own model list and its own chat
//! settings. Stored in `<config>/profiles/<slug>/{profile.toml,models.toml}`.
use crate::app::Look;
use crate::config::Config;
use crate::theme::{self, Theme};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const MAX: usize = 3;

/// The built-in profile: always there, can't be deleted, doesn't count
/// toward `MAX`. Grey look with the Prism art; starts with the models of
/// the profile that was active when it was made.
pub const DEFAULT: &str = "default";

/// Profiles that count toward `MAX` (all but the default one).
pub fn user_count(list: &[(String, Profile)]) -> usize {
    list.iter().filter(|(s, _)| s != DEFAULT).count()
}

/// Per-profile chat settings (a subset of `Config`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub effort: String,
    pub ctx: u32,
    pub threads: u32,
    pub temp: f32,
    pub reasoning: String,
    pub color: String,
    pub last_model: String,
    /// permission mode: plan | ask | auto (full is saved as auto)
    pub mode: String,
    /// chat memory: off | ask | auto (off unless the profile says otherwise)
    pub memory: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings::from_cfg(&Config::default())
    }
}

impl Settings {
    pub fn from_cfg(c: &Config) -> Settings {
        Settings {
            effort: c.effort.clone(),
            ctx: c.ctx,
            threads: c.threads,
            temp: c.temp,
            reasoning: c.reasoning.clone(),
            color: c.color.clone(),
            last_model: c.last_model.clone(),
            mode: c.mode.clone(),
            memory: c.memory.clone(),
        }
    }

    pub fn apply(&self, c: &mut Config) {
        c.effort = self.effort.clone();
        c.ctx = self.ctx;
        c.threads = self.threads;
        c.temp = self.temp;
        c.reasoning = self.reasoning.clone();
        c.color = self.color.clone();
        c.last_model = self.last_model.clone();
        c.mode = self.mode.clone();
        c.memory = self.memory.clone();
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Profile {
    /// logo word (block font, max 10 chars)
    pub name: String,
    /// header/subtitle text
    pub title: String,
    /// trailing title chars drawn in white
    pub title_white: usize,
    /// palette id from theme::PALETTES, or "custom"
    pub theme: String,
    pub theme_top: String,
    pub theme_bottom: String,
    /// art id from the library, "custom" or "none"
    pub art: String,
    /// rows of imported art when art = "custom"
    pub art_rows: Vec<String>,
    pub settings: Settings,
}

impl Default for Profile {
    fn default() -> Self {
        Profile::classic()
    }
}

impl Profile {
    /// Look of a brand-new install: LAIRZ logo, skull, blood red.
    pub fn fresh() -> Profile {
        Profile {
            name: "LAIRZ".into(),
            title: "LAIRZ".into(),
            title_white: 1,
            ..Profile::classic()
        }
    }

    /// Look of the built-in default profile: grey, Prism art.
    pub fn default_look() -> Profile {
        Profile {
            name: "DEFAULT".into(),
            title: "DEFAULT".into(),
            title_white: 0,
            theme: "mono".into(),
            art: "prism".into(),
            ..Profile::classic()
        }
    }

    /// The original Zoko57 look.
    pub fn classic() -> Profile {
        Profile {
            name: "ZOKO 57".into(),
            title: "Z0K057".into(),
            title_white: 2,
            theme: "blood".into(),
            theme_top: String::new(),
            theme_bottom: String::new(),
            art: "skull".into(),
            art_rows: Vec::new(),
            settings: Settings::default(),
        }
    }

    pub fn theme(&self) -> Theme {
        if self.theme == "custom" {
            match (theme::parse_hex(&self.theme_top), theme::parse_hex(&self.theme_bottom)) {
                (Some(a), Some(b)) => return Theme::from_gradient(a, b),
                _ => return Theme::blood(),
            }
        }
        Theme::by_id(&self.theme)
    }

    /// Art rows at the current art size (compact / large).
    pub fn art_rows(&self) -> Vec<String> {
        match self.art.as_str() {
            "custom" => crate::art::sized("custom", self.art_rows.clone()),
            "none" => Vec::new(),
            id => crate::art::sized(id, crate::art::by_id(id)),
        }
    }

    pub fn look(&self) -> Look {
        Look {
            title: self.title.clone(),
            title_white: self.title_white.min(self.title.chars().count()),
            logo: crate::font::render(&self.name),
            art: self.art_rows(),
            theme: self.theme(),
        }
    }

    /// Header text for a logo word: no spaces, as typed (uppercase).
    pub fn title_for(name: &str) -> String {
        crate::font::sanitize(name).replace(' ', "")
    }

    pub fn theme_name(&self) -> String {
        if self.theme == "custom" {
            return format!("custom {}→{}", self.theme_top, self.theme_bottom);
        }
        theme::PALETTES.iter().find(|p| p.0 == self.theme).map_or("Blood".into(), |p| p.1.to_string())
    }

    pub fn art_name(&self) -> String {
        match self.art.as_str() {
            "custom" => "custom".into(),
            "none" => "none".into(),
            id => crate::art::library().into_iter().find(|p| p.id == id).map_or(id.to_string(), |p| p.name),
        }
    }
}

pub fn dir(slug: &str) -> PathBuf {
    crate::paths::profiles_dir().join(slug)
}

pub fn models_path(slug: &str) -> PathBuf {
    dir(slug).join("models.toml")
}

fn file(slug: &str) -> PathBuf {
    dir(slug).join("profile.toml")
}

pub fn load(slug: &str) -> Option<Profile> {
    read(slug).ok().flatten()
}

/// Like `load`, but tells a missing file (Ok(None)) from one that does not
/// parse (Err), so a broken profile.toml is never replaced by defaults.
pub fn read(slug: &str) -> Result<Option<Profile>, String> {
    let Ok(s) = std::fs::read_to_string(file(slug)) else { return Ok(None) };
    toml::from_str(&s).map(Some).map_err(|e: toml::de::Error| format!("profile.toml: {}", e.message().trim().replace('\n', ", ")))
}

pub fn save(slug: &str, p: &Profile) -> Result<(), String> {
    std::fs::create_dir_all(dir(slug)).map_err(|e| e.to_string())?;
    let s = toml::to_string_pretty(p).map_err(|e| e.to_string())?;
    crate::paths::write_atomic(&file(slug), s.as_bytes()).map_err(|e| e.to_string())
}

/// Profiles on disk, oldest first (by folder creation order = name order of
/// a numeric prefix-free slug is not reliable, so sort by modified-at-create
/// time stored in the folder's metadata, falling back to the slug).
pub fn list() -> Vec<(String, Profile)> {
    let Ok(rd) = std::fs::read_dir(crate::paths::profiles_dir()) else { return Vec::new() };
    let mut v: Vec<(std::time::SystemTime, String, Profile)> = rd
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| {
            let slug = e.file_name().to_string_lossy().to_string();
            let p = load(&slug)?;
            let t = std::fs::metadata(file(&slug)).and_then(|m| m.created().or_else(|_| m.modified())).unwrap_or(std::time::UNIX_EPOCH);
            Some((t, slug, p))
        })
        .collect();
    // the default profile first, then by age
    v.sort_by(|a, b| (a.1 != DEFAULT).cmp(&(b.1 != DEFAULT)).then(a.0.cmp(&b.0)).then(a.1.cmp(&b.1)));
    v.into_iter().map(|(_, s, p)| (s, p)).collect()
}

/// Folder-safe id from a name, unique among existing profiles.
pub fn slug_for(name: &str) -> String {
    let base: String = name
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let base = if base.is_empty() { "profile".to_string() } else { base };
    let mut slug = base.clone();
    let mut n = 2;
    while dir(&slug).exists() {
        slug = format!("{base}-{n}");
        n += 1;
    }
    slug
}

/// Create a profile. `models_from`: copy that profile's models (None = the
/// example list). Returns the new slug.
pub fn create(p: &Profile, models_from: Option<&str>) -> Result<String, String> {
    if user_count(&list()) >= MAX {
        return Err(format!("you already have {MAX} profiles; delete one first"));
    }
    let slug = slug_for(&p.name);
    save(&slug, p)?;
    match models_from {
        Some(src) => copy_models(src, &slug)?,
        None => crate::model::write_defaults(&models_path(&slug)),
    }
    Ok(slug)
}

pub fn copy_models(from: &str, to: &str) -> Result<(), String> {
    let src = models_path(from);
    if src.is_file() {
        std::fs::copy(&src, models_path(to)).map(|_| ()).map_err(|e| e.to_string())
    } else {
        crate::model::write_defaults(&models_path(to));
        Ok(())
    }
}

pub fn copy_settings(from: &str, to: &str) -> Result<(), String> {
    let (Some(a), Some(mut b)) = (load(from), load(to)) else { return Err("profile not found".into()) };
    b.settings = a.settings;
    save(to, &b)
}

/// Delete a profile folder (only inside the profiles dir).
pub fn delete(slug: &str) -> Result<(), String> {
    if slug.is_empty() || slug.contains('/') || slug.contains("..") {
        return Err("bad profile id".into());
    }
    if slug == DEFAULT {
        return Err("the default profile can't be deleted".into());
    }
    let d = dir(slug);
    if !d.starts_with(crate::paths::profiles_dir()) || !d.join("profile.toml").is_file() {
        return Err("not a profile folder".into());
    }
    std::fs::remove_dir_all(&d).map_err(|e| e.to_string())
}

/// Make sure a profile exists. The old single setup (config.toml +
/// models.toml from Zoko57) becomes a "zoko57" profile with the classic
/// look; a brand-new install gets a "lairz" profile. Old files are left
/// untouched. Returns the active slug.
pub fn ensure(cfg: &Config) -> String {
    // the active profile.toml exists but does not parse: keep it active
    // (load_profile says so) instead of skipping or recreating it
    if !cfg.profile.is_empty() && read(&cfg.profile).is_err() {
        return cfg.profile.clone();
    }
    let all = list();
    if all.is_empty() {
        let legacy = crate::model::legacy_path();
        let (slug, mut p) = if legacy.is_file() {
            ("zoko57".to_string(), Profile::classic())
        } else {
            ("lairz".to_string(), Profile::fresh())
        };
        p.settings = Settings::from_cfg(cfg);
        if file(&slug).is_file() {
            return slug; // there but broken: never write over it
        }
        if save(&slug, &p).is_ok() {
            if legacy.is_file() {
                let _ = std::fs::copy(&legacy, models_path(&slug));
            } else {
                crate::model::write_defaults(&models_path(&slug));
            }
        }
        return slug;
    }
    if all.iter().any(|(s, _)| *s == cfg.profile) {
        cfg.profile.clone()
    } else {
        all[0].0.clone()
    }
}

/// Make sure the default profile exists; a new one copies the models and
/// chat settings of `from` (the active profile). Never touches an existing one.
pub fn ensure_default(from: &str) {
    if file(DEFAULT).is_file() {
        return;
    }
    let mut p = Profile::default_look();
    if let Some(src) = load(from) {
        p.settings = src.settings;
    }
    if save(DEFAULT, &p).is_ok() {
        let _ = copy_models(from, DEFAULT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classic_profile_is_the_original_look() {
        let l = Profile::classic().look();
        let c = Look::classic();
        assert_eq!((l.title, l.title_white, l.logo, l.art), (c.title, c.title_white, c.logo, c.art));
        assert_eq!(l.theme, Theme::blood());
    }

    #[test]
    fn custom_theme_and_art() {
        let mut p = Profile::classic();
        p.theme = "custom".into();
        p.theme_top = "#00ff00".into();
        p.theme_bottom = "#002200".into();
        assert_eq!(p.theme().top, (0, 255, 0));
        p.theme_bottom = "bad".into();
        assert_eq!(p.theme(), Theme::blood());
        p.art = "none".into();
        assert!(p.art_rows().is_empty());
        p.art = "custom".into();
        p.art_rows = vec!["  x".into()];
        assert_eq!(p.art_rows(), vec!["  x"]);
    }

    #[test]
    fn fresh_install_gets_lairz() {
        crate::paths::use_test_root("fresh");
        let slug = ensure(&Config::default());
        assert_eq!(slug, "lairz");
        let p = load(&slug).unwrap();
        assert_eq!((p.name.as_str(), p.title.as_str(), p.title_white), ("LAIRZ", "LAIRZ", 1));
    }

    #[test]
    fn titles() {
        assert_eq!(Profile::title_for("my lair 9"), "MYLAIR9");
    }

    #[test]
    fn profile_roundtrip_create_copy_delete() {
        let tmp = crate::paths::use_test_root("profile");
        let mut cfg = Config::default();
        cfg.effort = "high".into();
        // upgrade from Zoko57: the old models.toml means "classic" profile
        std::fs::create_dir_all(crate::paths::config_dir()).unwrap();
        std::fs::write(crate::model::legacy_path(), "[[model]]\nname = \"a\"\nlabel = \"A\"\npath = \"/x\"\n").unwrap();
        let first = ensure(&cfg);
        assert_eq!(first, "zoko57");
        assert_eq!(load(&first).unwrap().title, "Z0K057");
        assert_eq!(crate::model::check(&models_path(&first)), Ok(1));
        assert_eq!(load(&first).unwrap().settings.effort, "high");
        assert!(models_path(&first).is_file());

        // the built-in default profile: grey, Prism, the active models
        ensure_default(&first);
        let d = load(DEFAULT).unwrap();
        assert_eq!((d.theme.as_str(), d.art.as_str()), ("mono", "prism"));
        assert_eq!(d.settings.effort, "high");
        assert_eq!(std::fs::read(models_path(&first)).unwrap(), std::fs::read(models_path(DEFAULT)).unwrap());
        assert!(delete(DEFAULT).is_err());
        assert_eq!(list()[0].0, DEFAULT);

        let mut p = Profile::classic();
        p.name = "NEON".into();
        p.theme = "synth".into();
        let s2 = create(&p, Some(&first)).unwrap();
        assert_eq!(s2, "neon");
        assert_eq!(std::fs::read(models_path(&first)).unwrap(), std::fs::read(models_path(&s2)).unwrap());
        copy_settings(&first, &s2).unwrap();
        assert_eq!(load(&s2).unwrap().settings.effort, "high");

        p.name = "NEON".into();
        let s3 = create(&p, None).unwrap();
        assert_eq!(s3, "neon-2"); // unique slug
        assert!(create(&p, None).is_err()); // max 3 (default not counted)
        assert_eq!(list().len(), 4);
        assert_eq!(user_count(&list()), 3);

        delete(&s3).unwrap();
        assert!(delete("../x").is_err());
        assert_eq!(list().len(), 3);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn memory_is_off_unless_the_profile_says_so() {
        assert_eq!(Settings::default().memory, "off");
        assert_eq!(Profile::fresh().settings.memory, "off");
        // a profile.toml written before the setting existed
        let p: Profile = toml::from_str("name = \"X\"\n[settings]\neffort = \"low\"\n").unwrap();
        assert_eq!(p.settings.memory, "off");
        assert_eq!(p.settings.effort, "low");
    }
}

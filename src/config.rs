//! Réglages de Kinema, enregistrés en JSON dans `%APPDATA%\kinema\config.json`.
//! Le moteur (fond d'écran) les lit ; la galerie les modifie puis prévient le moteur.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Intervalles proposés (en minutes).
pub const INTERVALS: [u32; 8] = [1, 2, 5, 10, 15, 30, 60, 120];

/// Façon d'accrocher la vidéo au bureau Windows (selon la version de Windows 11).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum AttachMode {
    /// Kinema choisit seul.
    #[default]
    Auto,
    /// Fenêtre « WorkerW » derrière les icônes.
    Workerw,
    /// Directement dans « Progman », tout en bas.
    Progman,
}

/// Ce qui est affiché sur un écran.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", content = "path", rename_all = "lowercase")]
pub enum Source {
    /// Une seule vidéo, en boucle.
    Video(String),
    /// Toutes les vidéos d'un dossier, au hasard, changées toutes les N minutes.
    Folder(String),
    /// Toutes les vidéos de la bibliothèque, au hasard.
    Library,
}

impl Source {
    pub fn path(&self) -> &str {
        match self {
            Source::Video(p) | Source::Folder(p) => p,
            Source::Library => "",
        }
    }
}

/// Dernier élément d'un chemin (accepte `\\` et `/`).
pub fn file_name(path: &str) -> String {
    path.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or(path).to_string()
}

/// Clé d'une vidéo dans les réglages : chemin en minuscules et séparateurs unifiés
/// (Windows ignore la casse et accepte `/` comme `\`).
pub fn key(path: &str) -> String {
    path.to_lowercase().replace('/', "\\")
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    /// Dossiers et vidéos ajoutés dans la galerie.
    pub library: Vec<String>,
    /// Même fond sur tous les écrans.
    pub sync_screens: bool,
    /// Fond de tous les écrans (et des écrans sans réglage propre).
    pub source: Option<Source>,
    /// Fond propre à chaque écran (clé : nom Windows de l'écran), si `sync_screens` est faux.
    pub screen_sources: BTreeMap<String, Source>,
    /// Temps avant de passer à la vidéo suivante d'un dossier, en minutes.
    pub interval_minutes: u32,
    /// Vidéo muette (par défaut).
    pub mute: bool,
    /// Pause quand une application est en plein écran.
    pub pause_fullscreen: bool,
    /// Pause quand le PC fonctionne sur batterie.
    pub pause_battery: bool,
    /// Pause quand la session est verrouillée ou l'écran éteint.
    pub pause_locked: bool,
    /// Façon d'accrocher la vidéo au bureau (à changer si l'on ne voit rien).
    pub attach_mode: AttachMode,
    /// Noms choisis dans Kinema (clé : chemin en minuscules). Le fichier n'est pas renommé.
    pub names: BTreeMap<String, String>,
    /// Vidéos exclues de la lecture aléatoire (chemins en minuscules).
    pub hidden: BTreeSet<String>,
    /// Chercher les mises à jour au démarrage et chaque jour.
    pub check_updates: bool,

    // Anciens champs (v0.1), lus une fois pour la migration puis oubliés.
    #[serde(skip_serializing)]
    folder: Option<String>,
    #[serde(skip_serializing)]
    screen_folders: BTreeMap<String, String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            library: Vec::new(),
            sync_screens: true,
            source: None,
            screen_sources: BTreeMap::new(),
            interval_minutes: 10,
            mute: true,
            pause_fullscreen: true,
            pause_battery: true,
            pause_locked: true,
            attach_mode: AttachMode::Auto,
            names: BTreeMap::new(),
            hidden: BTreeSet::new(),
            check_updates: true,
            folder: None,
            screen_folders: BTreeMap::new(),
        }
    }
}

impl Config {
    /// Charge le fichier ; en cas d'absence ou d'erreur, renvoie les valeurs par défaut.
    pub fn load(path: &Path) -> Self {
        let mut cfg: Config = std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        cfg.migrate();
        cfg.interval_minutes = cfg.interval_minutes.clamp(1, 24 * 60);
        cfg
    }

    fn migrate(&mut self) {
        if let Some(f) = self.folder.take() {
            self.add_to_library(&f);
            if self.source.is_none() {
                self.source = Some(Source::Folder(f));
            }
        }
        for (screen, f) in std::mem::take(&mut self.screen_folders) {
            self.add_to_library(&f);
            self.screen_sources.entry(screen).or_insert(Source::Folder(f));
        }
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let json = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        // Fichier temporaire puis renommage : jamais de fichier à moitié écrit.
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, json)?;
        std::fs::rename(&tmp, path)
    }

    pub fn add_to_library(&mut self, path: &str) {
        if !self.library.iter().any(|p| p.eq_ignore_ascii_case(path)) {
            self.library.push(path.to_string());
        }
    }

    /// Retire une entrée de la bibliothèque et les fonds qui l'utilisaient.
    pub fn remove_from_library(&mut self, path: &str) {
        self.library.retain(|p| p != path);
        // Comparaison de texte (insensible à la casse, comme Windows) : le chemin lui-même ou ce qu'il contient.
        let prefix = path.to_lowercase();
        let uses = |s: &Source| {
            let p = s.path().to_lowercase();
            !p.is_empty()
                && (p == prefix || (p.starts_with(&prefix) && matches!(p.as_bytes().get(prefix.len()), Some(b'\\' | b'/'))))
        };
        if self.source.as_ref().is_some_and(uses) {
            self.source = None;
        }
        self.screen_sources.retain(|_, s| !uses(s));
    }

    /// Nom à afficher pour une vidéo : celui choisi dans Kinema, sinon le nom du fichier.
    pub fn display_name(&self, path: &str) -> String {
        self.names.get(&key(path)).cloned().unwrap_or_else(|| file_name(path))
    }

    /// Renomme une vidéo dans Kinema (nom vide : on revient au nom du fichier).
    pub fn rename(&mut self, path: &str, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            self.names.remove(&key(path));
        } else {
            self.names.insert(key(path), name.to_string());
        }
    }

    pub fn is_hidden(&self, path: &str) -> bool {
        self.hidden.contains(&key(path))
    }

    /// Autorise ou exclut une vidéo de la lecture aléatoire.
    pub fn set_hidden(&mut self, path: &str, hidden: bool) {
        if hidden {
            self.hidden.insert(key(path));
        } else {
            self.hidden.remove(&key(path));
        }
    }

    /// Fond à afficher sur un écran donné (`None` : laisser le fond de Windows).
    pub fn source_for(&self, screen: &str) -> Option<&Source> {
        if self.sync_screens { self.source.as_ref() } else { self.screen_sources.get(screen) }
    }

    /// Passe du mode « même fond partout » au mode « un fond par écran » (ou l'inverse).
    /// En séparant les écrans, chacun garde le fond commun comme point de départ.
    pub fn set_sync(&mut self, sync: bool, screens: &[String]) {
        if !sync && self.sync_screens {
            if let Some(src) = &self.source {
                for s in screens {
                    self.screen_sources.entry(s.clone()).or_insert_with(|| src.clone());
                }
            }
        }
        self.sync_screens = sync;
    }

    /// Applique un fond : à tous les écrans (`screen = None`) ou à un seul.
    pub fn set_source(&mut self, screen: Option<&str>, source: Source) {
        match screen {
            Some(s) if !self.sync_screens => {
                self.screen_sources.insert(s.to_string(), source);
            }
            _ => self.source = Some(source),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_the_agreed_ones() {
        let c = Config::default();
        assert!(c.mute && c.sync_screens && c.pause_fullscreen && c.pause_battery && c.pause_locked);
        assert_eq!(c.interval_minutes, 10);
        assert_eq!(c.source, None);
    }

    #[test]
    fn attach_mode_is_read_from_text() {
        let c: Config = serde_json::from_str(r#"{"attach_mode":"progman"}"#).unwrap();
        assert_eq!(c.attach_mode, AttachMode::Progman);
    }

    #[test]
    fn old_v01_file_is_migrated() {
        let dir = std::env::temp_dir().join(format!("kinema-mig-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        std::fs::write(&path, r#"{"folder":"C:\\Vid","screen_folders":{"\\\\.\\DISPLAY2":"D:\\B"}}"#).unwrap();
        let c = Config::load(&path);
        assert_eq!(c.source, Some(Source::Folder("C:\\Vid".into())));
        assert_eq!(c.screen_sources.get("\\\\.\\DISPLAY2"), Some(&Source::Folder("D:\\B".into())));
        assert_eq!(c.library, ["C:\\Vid", "D:\\B"]);
        c.save(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("screen_folders") && !text.contains("\"folder\":"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn splitting_screens_keeps_the_shared_background() {
        let mut c = Config::default();
        let screens = ["A".to_string(), "B".to_string()];
        c.set_source(None, Source::Folder("shared".into()));
        c.set_sync(false, &screens);
        c.set_source(Some("A"), Source::Video("a.mp4".into()));
        assert_eq!(c.source_for("A"), Some(&Source::Video("a.mp4".into())));
        assert_eq!(c.source_for("B"), Some(&Source::Folder("shared".into())));
        c.set_sync(true, &screens);
        assert_eq!(c.source_for("A"), Some(&Source::Folder("shared".into())));
    }

    #[test]
    fn removing_from_library_clears_sources_using_it() {
        let mut c = Config::default();
        c.add_to_library("C:\\Vid");
        c.add_to_library("C:\\vid"); // doublon (casse différente)
        assert_eq!(c.library.len(), 1);
        c.set_source(None, Source::Video("C:\\Vid\\a.mp4".into()));
        c.remove_from_library("C:\\Vid");
        assert!(c.library.is_empty());
        assert_eq!(c.source, None);
    }

    #[test]
    fn rename_and_hide() {
        let mut c = Config::default();
        assert_eq!(c.display_name("C:\\V\\plage.mp4"), "plage.mp4");
        assert_eq!(file_name("D:/Vidéos/Paysages/"), "Paysages");
        c.rename("C:\\V\\plage.mp4", "  Coucher de soleil ");
        assert_eq!(c.display_name("c:\\v\\PLAGE.mp4"), "Coucher de soleil");
        c.rename("C:\\V\\plage.mp4", "");
        assert!(c.names.is_empty());
        c.set_hidden("C:\\V\\a.mp4", true);
        assert!(c.is_hidden("c:\\v\\A.MP4"));
        c.set_hidden("C:\\V\\a.mp4", false);
        assert!(c.hidden.is_empty());
    }

    #[test]
    fn library_source_survives_library_changes() {
        let mut c = Config::default();
        c.add_to_library("C:\\Vid");
        c.set_source(None, Source::Library);
        c.remove_from_library("C:\\Vid");
        assert_eq!(c.source, Some(Source::Library));
        let json = serde_json::to_string(&c).unwrap();
        let back: Config = serde_json::from_str(&json).unwrap();
        assert_eq!(back.source, Some(Source::Library));
    }

    #[test]
    fn save_then_load_roundtrip() {
        let dir = std::env::temp_dir().join(format!("kinema-test-{}", std::process::id()));
        let path = dir.join("config.json");
        let mut c = Config { interval_minutes: 30, mute: false, ..Config::default() };
        c.set_source(None, Source::Video("x.mp4".into()));
        c.save(&path).unwrap();
        assert_eq!(Config::load(&path), c);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn broken_file_gives_defaults() {
        let dir = std::env::temp_dir().join(format!("kinema-bad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        std::fs::write(&path, "pas du json").unwrap();
        assert_eq!(Config::load(&path), Config::default());
        let _ = std::fs::remove_dir_all(dir);
    }
}

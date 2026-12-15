//! Réglages de Kinema, enregistrés en JSON dans `%APPDATA%\kinema\config.json`.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Intervalles proposés dans le menu (en minutes).
pub const INTERVALS: [u32; 7] = [1, 5, 10, 15, 30, 60, 120];

/// Façon d'accrocher la vidéo au bureau Windows (selon la version de Windows 11).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum AttachMode {
    /// Kinema choisit seul.
    #[default]
    Auto,
    /// Fenêtre « WorkerW » derrière les icônes (Windows 10 et Windows 11 avant 24H2).
    Workerw,
    /// Directement dans « Progman », tout en bas (Windows 11 24H2 et plus).
    Progman,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    /// Façon d'accrocher la vidéo au bureau (à changer si l'on ne voit rien).
    pub attach_mode: AttachMode,
    /// Temps avant de passer à la vidéo suivante, en minutes.
    pub interval_minutes: u32,
    /// Vidéo muette (par défaut).
    pub mute: bool,
    /// Même vidéo sur tous les écrans. Sinon, chaque écran a son dossier et sa rotation.
    pub sync_screens: bool,
    /// Dossier utilisé par défaut (et par tous les écrans en mode synchronisé).
    pub folder: Option<String>,
    /// Dossier propre à chaque écran (clé : nom de l'écran), mode non synchronisé.
    pub screen_folders: BTreeMap<String, String>,
    /// Pause quand une application est en plein écran.
    pub pause_fullscreen: bool,
    /// Pause quand le PC fonctionne sur batterie.
    pub pause_battery: bool,
    /// Pause quand la session est verrouillée ou l'écran éteint.
    pub pause_locked: bool,
    /// Lancer Kinema au démarrage de Windows.
    pub autostart: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            attach_mode: AttachMode::Auto,
            interval_minutes: 10,
            mute: true,
            sync_screens: true,
            folder: None,
            screen_folders: BTreeMap::new(),
            pause_fullscreen: true,
            pause_battery: true,
            pause_locked: true,
            autostart: false,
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
        cfg.interval_minutes = cfg.interval_minutes.clamp(1, 24 * 60);
        cfg
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let json = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        // Écriture dans un fichier temporaire puis renommage : jamais de fichier à moitié écrit.
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, json)?;
        std::fs::rename(&tmp, path)
    }

    /// Dossier à utiliser pour un écran donné.
    pub fn folder_for(&self, screen: &str) -> Option<PathBuf> {
        let own = if self.sync_screens { None } else { self.screen_folders.get(screen) };
        own.or(self.folder.as_ref()).map(PathBuf::from)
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
    }

    #[test]
    fn attach_mode_is_read_from_text() {
        let c: Config = serde_json::from_str(r#"{"attach_mode":"progman"}"#).unwrap();
        assert_eq!(c.attach_mode, AttachMode::Progman);
        assert_eq!(Config::default().attach_mode, AttachMode::Auto);
    }

    #[test]
    fn partial_file_is_completed_with_defaults() {
        let c: Config = serde_json::from_str(r#"{"interval_minutes":5}"#).unwrap();
        assert_eq!(c.interval_minutes, 5);
        assert!(c.mute);
    }

    #[test]
    fn folder_for_respects_sync_mode() {
        let mut c = Config { folder: Some("shared".into()), ..Config::default() };
        c.screen_folders.insert("A".into(), "own".into());
        assert_eq!(c.folder_for("A"), Some(PathBuf::from("shared")));
        c.sync_screens = false;
        assert_eq!(c.folder_for("A"), Some(PathBuf::from("own")));
        assert_eq!(c.folder_for("B"), Some(PathBuf::from("shared")));
    }

    #[test]
    fn save_then_load_roundtrip() {
        let dir = std::env::temp_dir().join(format!("kinema-test-{}", std::process::id()));
        let path = dir.join("config.json");
        let c = Config { interval_minutes: 30, mute: false, ..Config::default() };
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

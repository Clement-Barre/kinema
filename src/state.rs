//! Ce que le moteur est en train de jouer, écrit dans `%APPDATA%\kinema\state.json`
//! pour que la galerie l'affiche (contour bleu sur la vidéo en cours).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlayState {
    /// Vidéo en cours, par écran (nom Windows de l'écran).
    pub playing: BTreeMap<String, String>,
    pub paused: bool,
}

impl PlayState {
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) {
        if let Ok(json) = serde_json::to_string(self) {
            let tmp = path.with_extension("json.tmp");
            if std::fs::write(&tmp, json).is_ok() {
                let _ = std::fs::rename(&tmp, path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_missing_file() {
        let dir = std::env::temp_dir().join(format!("kinema-state-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("state.json");
        assert_eq!(PlayState::load(&path), PlayState::default());
        let mut s = PlayState::default();
        s.playing.insert("\\\\.\\DISPLAY1".into(), "C:\\a.mp4".into());
        s.save(&path);
        assert_eq!(PlayState::load(&path), s);
        let _ = std::fs::remove_dir_all(dir);
    }
}

//! Réglages de Kinema, enregistrés en JSON dans `%APPDATA%\kinema\config.json`.
//! Le moteur (fond d'écran) les lit ; la galerie les modifie puis prévient le moteur.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Limites d'images par seconde proposées (0 : cadence de la vidéo).
pub const FPS_CHOICES: [u32; 3] = [0, 30, 15];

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
    /// Les vidéos d'une playlist (identifiée par son nom), au hasard.
    Playlist(String),
}

impl Source {
    /// Chemin sur le disque (vide pour la bibliothèque et les playlists).
    pub fn path(&self) -> &str {
        match self {
            Source::Video(p) | Source::Folder(p) => p,
            Source::Library | Source::Playlist(_) => "",
        }
    }
}

/// Groupe de vidéos choisies à la main (un thème), lisible en aléatoire.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct PlaylistDef {
    pub name: String,
    pub videos: Vec<String>,
}

/// Deux noms de playlist sont-ils les mêmes, sans tenir compte des majuscules (accents compris) ?
pub fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// Dernier élément d'un chemin (accepte `\\` et `/`).
pub fn file_name(path: &str) -> String {
    path.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or(path).to_string()
}

/// Titre lisible tiré d'un nom de fichier : « arceus-pokemon.3840x2160.mp4 » donne « Arceus pokemon ».
/// L'extension, puis la résolution et les signatures de sites en fin de nom sont retirées.
pub fn pretty_name(path: &str) -> String {
    let file = file_name(path);
    let stem = file.rsplit_once('.').map_or(file.as_str(), |(s, _)| s);
    let mut words: Vec<&str> = stem.split(|c: char| matches!(c, '-' | '_' | '.') || c.is_whitespace()).filter(|w| !w.is_empty()).collect();
    let noise = |w: &str| {
        let w = w.to_ascii_lowercase();
        let size = w.split_once('x').is_some_and(|(a, b)| a.parse::<u32>().is_ok() && b.parse::<u32>().is_ok());
        size || matches!(w.as_str(), "4k" | "1080p" | "1440p" | "2160p" | "uhd" | "hd" | "live" | "wallpaper" | "moewalls" | "com")
    };
    while words.last().is_some_and(|w| noise(w)) {
        words.pop();
    }
    let title = words.join(" ");
    let mut chars = title.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => file,
    }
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
    /// Playlists créées dans la galerie.
    pub playlists: Vec<PlaylistDef>,
    /// Pause sur un écran dont le bureau est entièrement caché par des fenêtres.
    pub pause_covered: bool,
    /// Images par seconde affichées au plus : 0 = cadence de la vidéo, sinon 30 ou 15.
    pub max_fps: u32,

    // Anciens champs (v0.1 et 0.4.1), lus une fois pour la migration puis oubliés.
    /// 0.4.1 : simple interrupteur « limiter à 30 images/s ».
    #[serde(skip_serializing)]
    limit_fps: Option<bool>,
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
            playlists: Vec::new(),
            pause_covered: true,
            max_fps: 30,
            limit_fps: None,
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
        if self.limit_fps.take() == Some(false) {
            self.max_fps = 0;
        }
        if !FPS_CHOICES.contains(&self.max_fps) {
            self.max_fps = 30;
        }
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

    /// Nom à afficher pour une vidéo : celui choisi dans Kinema, sinon tiré du nom du fichier.
    pub fn display_name(&self, path: &str) -> String {
        self.names.get(&key(path)).cloned().unwrap_or_else(|| pretty_name(path))
    }

    /// Renomme une vidéo dans Kinema (nom vide : on revient au nom du fichier).
    pub fn rename(&mut self, path: &str, name: &str) {
        let name = name.trim();
        if name.is_empty() || name == pretty_name(path) {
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

    pub fn playlist(&self, name: &str) -> Option<&PlaylistDef> {
        self.playlists.iter().find(|p| same_name(&p.name, name))
    }

    /// Crée une playlist vide. `None` si le nom est vide ou déjà pris (sans tenir compte de la casse).
    pub fn create_playlist(&mut self, name: &str) -> Option<String> {
        let name = name.trim();
        if name.is_empty() || self.playlist(name).is_some() {
            return None;
        }
        self.playlists.push(PlaylistDef { name: name.to_string(), videos: Vec::new() });
        Some(name.to_string())
    }

    /// Ajoute une vidéo à une playlist (sans doublon). Vrai si elle a été ajoutée.
    pub fn add_to_playlist(&mut self, name: &str, video: &str) -> bool {
        let Some(p) = self.playlists.iter_mut().find(|p| same_name(&p.name, name)) else { return false };
        if p.videos.iter().any(|v| key(v) == key(video)) {
            return false;
        }
        p.videos.push(video.to_string());
        true
    }

    pub fn remove_from_playlist(&mut self, name: &str, video: &str) {
        if let Some(p) = self.playlists.iter_mut().find(|p| same_name(&p.name, name)) {
            p.videos.retain(|v| key(v) != key(video));
        }
    }

    /// Renomme une playlist (les fonds qui l'utilisaient la suivent). Faux si le nouveau nom est
    /// vide ou pris par une autre playlist.
    pub fn rename_playlist(&mut self, old: &str, new: &str) -> bool {
        let new = new.trim();
        if new.is_empty() || self.playlist(old).is_none() {
            return false;
        }
        if self.playlist(new).is_some_and(|p| !same_name(&p.name, old)) {
            return false;
        }
        if let Some(p) = self.playlists.iter_mut().find(|p| same_name(&p.name, old)) {
            p.name = new.to_string();
        }
        let fix = |s: &mut Source| {
            if matches!(s, Source::Playlist(n) if same_name(n, old)) {
                *s = Source::Playlist(new.to_string());
            }
        };
        self.source.iter_mut().for_each(fix);
        self.screen_sources.values_mut().for_each(fix);
        true
    }

    /// Supprime une playlist et les fonds qui l'utilisaient (les vidéos ne sont pas touchées).
    pub fn delete_playlist(&mut self, name: &str) {
        self.playlists.retain(|p| !same_name(&p.name, name));
        let uses = |s: &Source| matches!(s, Source::Playlist(n) if same_name(n, name));
        if self.source.as_ref().is_some_and(uses) {
            self.source = None;
        }
        self.screen_sources.retain(|_, s| !uses(s));
    }

    /// Fond à afficher sur un écran donné (`None` : laisser le fond de Windows).
    pub fn source_for(&self, screen: &str) -> Option<&Source> {
        if self.sync_screens { self.source.as_ref() } else { self.screen_sources.get(screen) }
    }

    /// Peut-on passer de ces réglages à `new` en changeant seulement les vidéos, sans recréer les
    /// fenêtres de fond ? Oui si le mode d'accroche et les écrans qui ont un fond sont les mêmes.
    /// Renvoie alors, pour chaque écran de `screens`, si son fond a changé.
    pub fn changed_screens(&self, new: &Config, screens: &[String]) -> Option<Vec<bool>> {
        if self.attach_mode != new.attach_mode {
            return None;
        }
        let changed = screens
            .iter()
            .map(|s| new.source_for(s).is_some().then(|| self.source_for(s) != new.source_for(s)))
            .collect::<Option<Vec<bool>>>()?;
        // En mode « même fond », les écrans restent ensemble : si l'un change, tous changent.
        let together = new.sync_screens && changed.contains(&true);
        Some(changed.into_iter().map(|c| c || together).collect())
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
        assert_eq!(c.display_name("C:\\V\\plage.mp4"), "Plage");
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
    fn playlists_create_add_remove() {
        let mut c = Config::default();
        assert_eq!(c.create_playlist("  Planètes "), Some("Planètes".to_string()));
        assert_eq!(c.create_playlist("planètes"), None, "nom déjà pris");
        assert_eq!(c.create_playlist("   "), None, "nom vide");
        assert!(c.add_to_playlist("PLANÈTES", "C:\\V\\a.mp4"));
        assert!(!c.add_to_playlist("Planètes", "c:/v/A.mp4"), "même vidéo, autre écriture du chemin");
        assert!(!c.add_to_playlist("Inconnue", "C:\\V\\b.mp4"));
        assert!(c.add_to_playlist("Planètes", "C:\\V\\b.mp4"));
        // Une vidéo peut être dans plusieurs playlists.
        c.create_playlist("Jeux");
        assert!(c.add_to_playlist("Jeux", "C:\\V\\a.mp4"));
        c.remove_from_playlist("Planètes", "c:\\v\\a.mp4");
        assert_eq!(c.playlist("Planètes").unwrap().videos, ["C:\\V\\b.mp4"]);
        assert_eq!(c.playlist("Jeux").unwrap().videos.len(), 1);
    }

    #[test]
    fn playlist_rename_and_delete_follow_the_sources() {
        let mut c = Config::default();
        c.create_playlist("Planètes");
        c.create_playlist("Jeux");
        c.set_source(None, Source::Playlist("Planètes".into()));
        c.screen_sources.insert("B".into(), Source::Playlist("Planètes".into()));
        assert!(!c.rename_playlist("Planètes", "jeux"), "pris par une autre playlist");
        assert!(!c.rename_playlist("Planètes", " "), "vide");
        assert!(c.rename_playlist("Planètes", "Espace"));
        assert_eq!(c.source, Some(Source::Playlist("Espace".into())));
        assert_eq!(c.screen_sources.get("B"), Some(&Source::Playlist("Espace".into())));
        assert!(c.rename_playlist("Espace", "ESPACE"), "changer la casse de son propre nom");
        c.delete_playlist("espace");
        assert_eq!(c.source, None);
        assert!(c.screen_sources.is_empty());
        assert_eq!(c.playlists.len(), 1);
    }

    #[test]
    fn old_config_without_playlists_still_loads_and_playlist_source_roundtrips() {
        let c: Config = serde_json::from_str(r#"{"source":{"kind":"library"}}"#).unwrap();
        assert!(c.playlists.is_empty());
        let mut c = Config::default();
        c.create_playlist("Mix");
        c.add_to_playlist("Mix", "a.mp4");
        c.set_source(None, Source::Playlist("Mix".into()));
        let back: Config = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(back, c);
    }

    #[test]
    fn removing_a_library_entry_does_not_touch_playlist_sources() {
        let mut c = Config::default();
        c.add_to_library("C:\\Vid");
        c.create_playlist("Mix");
        c.set_source(None, Source::Playlist("Mix".into()));
        c.remove_from_library("C:\\Vid");
        assert_eq!(c.source, Some(Source::Playlist("Mix".into())));
    }

    #[test]
    fn fps_setting_defaults_and_migrates_from_0_4_1() {
        assert_eq!(Config::default().max_fps, 30);
        let on: Config = serde_json::from_str(r#"{"limit_fps":true}"#).unwrap();
        let mut on = on;
        on.migrate();
        assert_eq!(on.max_fps, 30);
        let mut off: Config = serde_json::from_str(r#"{"limit_fps":false}"#).unwrap();
        off.migrate();
        assert_eq!(off.max_fps, 0, "l'utilisateur avait coupé la limite");
        let mut odd: Config = serde_json::from_str(r#"{"max_fps":47}"#).unwrap();
        odd.migrate();
        assert_eq!(odd.max_fps, 30, "valeur inconnue : retour à la valeur par défaut");
        let mut c: Config = serde_json::from_str(r#"{"max_fps":15}"#).unwrap();
        c.migrate();
        assert_eq!(c.max_fps, 15);
        assert!(!serde_json::to_string(&c).unwrap().contains("limit_fps"));
    }

    #[test]
    fn switching_videos_keeps_the_windows_when_screens_stay_the_same() {
        let screens = ["A".to_string(), "B".to_string()];
        let video = |p: &str| Source::Video(p.into());
        let mut old = Config::default();
        old.set_source(None, video("1.mp4"));
        let mut new = old.clone();
        assert_eq!(old.changed_screens(&new, &screens), Some(vec![false, false]));
        new.set_source(None, video("2.mp4"));
        assert_eq!(old.changed_screens(&new, &screens), Some(vec![true, true]));
        // Un fond par écran : seul l'écran modifié change.
        new = old.clone();
        new.set_sync(false, &screens);
        let split = new.clone();
        new.set_source(Some("B"), video("2.mp4"));
        assert_eq!(split.changed_screens(&new, &screens), Some(vec![false, true]));
        // Un écran perd son fond, ou le mode d'accroche change : il faut recréer les fenêtres.
        assert_eq!(old.changed_screens(&Config::default(), &screens), None);
        new = old.clone();
        new.attach_mode = AttachMode::Progman;
        assert_eq!(old.changed_screens(&new, &screens), None);
    }

    #[test]
    fn file_names_become_readable_titles() {
        for (file, title) in [
            ("arceus-pokemon.3840x2160.mp4", "Arceus pokemon"),
            ("flea-caravan-hollow-knight-silksong-moewalls-com.mp4", "Flea caravan hollow knight silksong"),
            ("celeste-summit-ending-live-wallpaper.mp4", "Celeste summit ending"),
            ("swimming_with_whales_4K.webm.mp4", "Swimming with whales 4K webm"),
            ("éclipse - 1080p.mov", "Éclipse"),
            ("live and let die.mkv", "Live and let die"),
            ("1920x1080.mp4", "1920x1080.mp4"),
        ] {
            assert_eq!(pretty_name(&format!("C:\\V\\{file}")), title, "{file}");
        }
        // Valider la boîte « Renommer » sans rien changer ne fige pas le nom.
        let mut c = Config::default();
        c.rename("a-b.mp4", "A b");
        assert!(c.names.is_empty());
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

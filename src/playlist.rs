//! Liste de vidéos d'un dossier, lue dans un ordre aléatoire sans répétition.

use crate::config::{Config, Source};
use std::path::{Path, PathBuf};

/// Formats lus nativement par Media Foundation (décodage matériel possible).
const EXTENSIONS: [&str; 6] = ["mp4", "m4v", "mov", "wmv", "avi", "mkv"];

pub fn is_video(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
        .unwrap_or(false)
}

/// Vidéos d'un dossier et de ses sous-dossiers (4 niveaux au plus), triées par chemin.
pub fn scan(folder: &Path) -> Vec<PathBuf> {
    fn walk(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = entry.path();
            if p.is_dir() {
                if depth < 4 {
                    walk(&p, depth + 1, out);
                }
            } else if is_video(&p) {
                out.push(p);
            }
        }
    }
    let mut v = Vec::new();
    walk(folder, 0, &mut v);
    v.sort();
    v
}

/// Toutes les vidéos de la bibliothèque (dossiers lus en entier, vidéos seules), sans doublon.
pub fn library_files(cfg: &Config) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in &cfg.library {
        let p = Path::new(entry);
        if p.is_dir() {
            out.extend(scan(p));
        } else if is_video(p) {
            out.push(p.to_path_buf());
        }
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|f| seen.insert(crate::config::key(&f.to_string_lossy())));
    out
}

/// Vidéos candidates pour un fond en lecture aléatoire, sans celles exclues par l'utilisateur.
/// Une vidéo fixe est toujours jouée, même exclue de l'aléatoire.
pub fn files_for(source: &Source, cfg: &Config) -> Vec<PathBuf> {
    let files = match source {
        Source::Video(p) => return vec![PathBuf::from(p)],
        Source::Folder(f) => scan(Path::new(f)),
        Source::Library => library_files(cfg),
        // Les vidéos de la playlist qui existent encore sur le disque.
        Source::Playlist(name) => cfg
            .playlist(name)
            .map(|p| p.videos.iter().map(PathBuf::from).filter(|f| f.is_file()).collect())
            .unwrap_or_default(),
    };
    files.into_iter().filter(|f| !cfg.is_hidden(&f.to_string_lossy())).collect()
}

/// Ce que lance le bouton « Lecture aléatoire » selon ce qui est ouvert dans la galerie :
/// une playlist, une entrée de la bibliothèque (seul un dossier se mélange) ou « toutes les vidéos ».
pub fn random_source(cfg: &Config, playlist: Option<&str>, entry: Option<&str>) -> Option<Source> {
    match (playlist, entry) {
        (Some(name), _) => cfg.playlist(name).filter(|p| !p.videos.is_empty()).map(|p| Source::Playlist(p.name.clone())),
        (None, Some(path)) => Path::new(path).is_dir().then(|| Source::Folder(path.to_string())),
        (None, None) => (!cfg.library.is_empty()).then_some(Source::Library),
    }
}

/// Tirage au sort « en sac » : chaque vidéo passe une fois avant que le cycle recommence,
/// et la dernière jouée n'est jamais rejouée juste après le mélange suivant.
#[derive(Default)]
pub struct Shuffler {
    queue: Vec<PathBuf>,
    last: Option<PathBuf>,
}

impl Shuffler {
    pub fn next(&mut self, files: &[PathBuf]) -> Option<PathBuf> {
        if files.is_empty() {
            return None;
        }
        // Retire de la file ce qui n'existe plus dans le dossier.
        self.queue.retain(|p| files.contains(p));
        if self.queue.is_empty() {
            self.queue = files.to_vec();
            fastrand::shuffle(&mut self.queue);
            if self.queue.len() > 1 && self.queue.last() == self.last.as_ref() {
                let n = self.queue.len();
                self.queue.swap(0, n - 1);
            }
        }
        let pick = self.queue.pop();
        self.last = pick.clone();
        pick
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(n: usize) -> Vec<PathBuf> {
        (0..n).map(|i| PathBuf::from(format!("v{i}.mp4"))).collect()
    }

    #[test]
    fn recognises_extensions_case_insensitively() {
        assert!(is_video(Path::new("a.MP4")));
        assert!(is_video(Path::new("dir/b.mkv")));
        assert!(!is_video(Path::new("c.txt")));
        assert!(!is_video(Path::new("noext")));
    }

    #[test]
    fn every_video_plays_once_per_cycle() {
        let f = files(5);
        let mut s = Shuffler::default();
        let mut seen: Vec<_> = (0..5).map(|_| s.next(&f).unwrap()).collect();
        seen.sort();
        assert_eq!(seen, f);
    }

    #[test]
    fn no_immediate_repeat_across_cycles() {
        let f = files(3);
        let mut s = Shuffler::default();
        let mut prev = s.next(&f).unwrap();
        for _ in 0..200 {
            let n = s.next(&f).unwrap();
            assert_ne!(n, prev);
            prev = n;
        }
    }

    #[test]
    fn single_video_and_empty_folder() {
        let mut s = Shuffler::default();
        assert_eq!(s.next(&[]), None);
        let f = files(1);
        assert_eq!(s.next(&f), Some(f[0].clone()));
        assert_eq!(s.next(&f), Some(f[0].clone()));
    }

    #[test]
    fn scan_filters_and_sorts() {
        let dir = std::env::temp_dir().join(format!("kinema-scan-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for n in ["b.mp4", "a.mkv", "notes.txt"] {
            std::fs::write(dir.join(n), b"").unwrap();
        }
        let found = scan(&dir);
        let names: Vec<_> = found.iter().map(|p| p.file_name().unwrap().to_str().unwrap()).collect();
        assert_eq!(names, ["a.mkv", "b.mp4"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn hidden_videos_are_left_out_of_random_play() {
        let dir = std::env::temp_dir().join(format!("kinema-hide-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        for n in ["a.mp4", "b.mp4", "sub/c.mp4"] {
            std::fs::write(dir.join(n), b"").unwrap();
        }
        let solo = dir.join("sub/c.mp4").to_string_lossy().to_string();
        let mut cfg = Config::default();
        cfg.add_to_library(&dir.to_string_lossy());
        cfg.add_to_library(&solo); // déjà dans le dossier : pas de doublon
        assert_eq!(library_files(&cfg).len(), 3);
        cfg.set_hidden(&dir.join("a.mp4").to_string_lossy(), true);
        assert_eq!(files_for(&Source::Library, &cfg).len(), 2);
        assert_eq!(files_for(&Source::Folder(dir.to_string_lossy().into()), &cfg).len(), 2);
        // Une vidéo fixe reste jouée même si elle est exclue de l'aléatoire.
        let a = dir.join("a.mp4").to_string_lossy().to_string();
        assert_eq!(files_for(&Source::Video(a.clone()), &cfg), vec![PathBuf::from(a)]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn playlist_plays_only_its_existing_and_visible_videos() {
        let dir = std::env::temp_dir().join(format!("kinema-pl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for n in ["a.mp4", "b.mp4", "c.mp4"] {
            std::fs::write(dir.join(n), b"").unwrap();
        }
        let p = |n: &str| dir.join(n).to_string_lossy().to_string();
        let mut cfg = Config::default();
        cfg.create_playlist("Mix");
        for v in [p("a.mp4"), p("b.mp4"), p("absente.mp4")] {
            cfg.add_to_playlist("Mix", &v);
        }
        let src = Source::Playlist("Mix".into());
        assert_eq!(files_for(&src, &cfg).len(), 2, "la vidéo absente du disque est ignorée");
        cfg.set_hidden(&p("a.mp4"), true);
        assert_eq!(files_for(&src, &cfg), vec![PathBuf::from(p("b.mp4"))], "l'exclusion s'applique aussi");
        assert!(files_for(&Source::Playlist("Inconnue".into()), &cfg).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn random_button_targets_what_is_open_in_the_gallery() {
        let mut cfg = Config::default();
        assert_eq!(random_source(&cfg, None, None), None, "bibliothèque vide : pas de bouton");
        let dir = std::env::temp_dir().to_string_lossy().to_string();
        cfg.add_to_library(&dir);
        cfg.create_playlist("Mix");
        assert_eq!(random_source(&cfg, None, None), Some(Source::Library));
        assert_eq!(random_source(&cfg, None, Some(&dir)), Some(Source::Folder(dir.clone())));
        assert_eq!(random_source(&cfg, None, Some("une-video.mp4")), None, "une vidéo seule ne se mélange pas");
        assert_eq!(random_source(&cfg, Some("Mix"), None), None, "playlist vide");
        cfg.add_to_playlist("Mix", "a.mp4");
        // Le bug : avec une playlist ouverte, le bouton lançait toute la bibliothèque.
        assert_eq!(random_source(&cfg, Some("Mix"), None), Some(Source::Playlist("Mix".into())));
    }

    #[test]
    fn scan_goes_into_subfolders() {
        let dir = std::env::temp_dir().join(format!("kinema-sub-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("a/b")).unwrap();
        std::fs::write(dir.join("a/b/deep.mp4"), b"").unwrap();
        std::fs::write(dir.join("top.mp4"), b"").unwrap();
        assert_eq!(scan(&dir).len(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }
}

//! Liste de vidéos d'un dossier, lue dans un ordre aléatoire sans répétition.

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
    fn scan_goes_into_subfolders() {
        let dir = std::env::temp_dir().join(format!("kinema-sub-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("a/b")).unwrap();
        std::fs::write(dir.join("a/b/deep.mp4"), b"").unwrap();
        std::fs::write(dir.join("top.mp4"), b"").unwrap();
        assert_eq!(scan(&dir).len(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }
}

//! Mises à jour : lecture de la dernière release GitHub et comparaison des versions.
//! (Le téléchargement lui-même est dans `sys.rs`, propre à Windows.)

use serde::Deserialize;

/// Adresse de l'API GitHub (dépôt public) donnant la dernière version publiée.
pub const LATEST_URL: &str = "https://api.github.com/repos/Clement-Barre/kinema/releases/latest";

#[derive(Debug, Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Debug, Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Available {
    pub version: String,
    pub installer_url: String,
}

/// « v0.3.0 » ou « 0.3.0 » -> (0, 3, 0)
pub fn parse_version(s: &str) -> Option<(u32, u32, u32)> {
    let s = s.trim().trim_start_matches(['v', 'V']);
    let core = s.split(['-', '+']).next()?;
    let mut it = core.split('.').map(|p| p.parse::<u32>().ok());
    let v = (it.next()??, it.next().flatten().unwrap_or(0), it.next().flatten().unwrap_or(0));
    Some(v)
}

/// Lit la réponse de GitHub : renvoie la mise à jour si elle est plus récente que `current`.
pub fn newer_release(json: &str, current: &str) -> Option<Available> {
    let r: Release = serde_json::from_str(json).ok()?;
    if r.draft || r.prerelease {
        return None;
    }
    let (new, cur) = (parse_version(&r.tag_name)?, parse_version(current)?);
    if new <= cur {
        return None;
    }
    let asset = r
        .assets
        .iter()
        .find(|a| a.name.starts_with("KinemaSetup") && a.name.ends_with(".exe"))?;
    Some(Available {
        version: r.tag_name.trim_start_matches(['v', 'V']).to_string(),
        installer_url: asset.browser_download_url.clone(),
    })
}

/// Jour calendrier local (année, mois, jour).
pub type Day = (u16, u8, u8);

/// Heure locale à partir de laquelle la recherche quotidienne a lieu.
pub const CHECK_HOUR: u16 = 9;

/// La recherche quotidienne est-elle due ? Une fois par jour, à partir de 9 h, ou tout de suite
/// si aucune recherche n'a encore été faite (premier lancement, fichier absent ou illisible).
/// Si le PC était éteint à 9 h, la recherche se fait dès qu'il est rallumé.
pub fn check_due(today: Day, hour: u16, last: Option<Day>) -> bool {
    match last {
        None => true,
        Some(d) => d != today && hour >= CHECK_HOUR,
    }
}

pub fn format_day(d: Day) -> String {
    format!("{:04}-{:02}-{:02}", d.0, d.1, d.2)
}

pub fn parse_day(s: &str) -> Option<Day> {
    let mut it = s.trim().split('-');
    let d = (it.next()?.parse().ok()?, it.next()?.parse().ok()?, it.next()?.parse().ok()?);
    if it.next().is_some() || !(1..=12).contains(&d.1) || !(1..=31).contains(&d.2) {
        return None;
    }
    Some(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    const JSON: &str = r#"{"tag_name":"v0.4.1","draft":false,"prerelease":false,"assets":[
        {"name":"kinema-0.4.1-portable.exe","browser_download_url":"https://x/portable"},
        {"name":"KinemaSetup-0.4.1.exe","browser_download_url":"https://x/setup"}]}"#;

    #[test]
    fn versions_compare_numerically() {
        assert_eq!(parse_version("v0.10.2"), Some((0, 10, 2)));
        assert!(parse_version("0.10.0") > parse_version("0.9.9"));
        assert_eq!(parse_version("v1.2"), Some((1, 2, 0)));
        assert_eq!(parse_version("abc"), None);
    }

    #[test]
    fn finds_newer_installer() {
        let a = newer_release(JSON, "0.3.0").unwrap();
        assert_eq!(a.version, "0.4.1");
        assert_eq!(a.installer_url, "https://x/setup");
    }

    #[test]
    fn same_or_older_is_not_an_update() {
        assert_eq!(newer_release(JSON, "0.4.1"), None);
        assert_eq!(newer_release(JSON, "0.5.0"), None);
    }

    #[test]
    fn daily_check_schedule() {
        let today = (2026, 12, 16);
        let yesterday = Some((2026, 12, 15));
        assert!(check_due(today, 3, None), "jamais cherché : tout de suite");
        assert!(!check_due(today, 8, yesterday), "avant 9 h : on attend");
        assert!(check_due(today, 9, yesterday), "à 9 h pile");
        assert!(check_due(today, 17, yesterday), "PC rallumé l'après-midi : dès que possible");
        assert!(!check_due(today, 17, Some(today)), "déjà fait aujourd'hui");
        assert!(check_due(today, 10, Some((2026, 12, 10))), "plusieurs jours sans PC");
    }

    #[test]
    fn day_roundtrip_and_garbage() {
        assert_eq!(parse_day(&format_day((2026, 1, 5))), Some((2026, 1, 5)));
        assert_eq!(parse_day(" 2026-12-15\n"), Some((2026, 12, 15)));
        assert_eq!(parse_day("n'importe quoi"), None);
        assert_eq!(parse_day("2026-13-01"), None);
        assert_eq!(parse_day("2026-12-15-3"), None);
    }

    #[test]
    fn prerelease_and_garbage_are_ignored() {
        assert_eq!(newer_release(&JSON.replace("\"prerelease\":false", "\"prerelease\":true"), "0.1.0"), None);
        assert_eq!(newer_release("{\"message\":\"Not Found\"}", "0.1.0"), None);
    }
}

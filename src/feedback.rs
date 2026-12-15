//! Retours des utilisateurs : adresses des formulaires GitHub (bug, idée, liste des retours).

pub const REPO_URL: &str = "https://github.com/Clement-Barre/kinema";

/// 0 : signaler un problème, 1 : proposer une idée, autre : liste des retours existants.
/// Seul le numéro de version est pré-rempli ; rien d'autre n'est envoyé.
pub fn url(kind: i32, version: &str) -> String {
    let v: String = version.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-')).collect();
    match kind {
        0 => format!("{REPO_URL}/issues/new?template=bug.yml&version={v}"),
        1 => format!("{REPO_URL}/issues/new?template=idee.yml&version={v}"),
        _ => format!("{REPO_URL}/issues"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_for_each_kind() {
        assert_eq!(url(0, "0.4.0"), "https://github.com/Clement-Barre/kinema/issues/new?template=bug.yml&version=0.4.0");
        assert_eq!(url(1, "0.4.0"), "https://github.com/Clement-Barre/kinema/issues/new?template=idee.yml&version=0.4.0");
        assert_eq!(url(2, "0.4.0"), "https://github.com/Clement-Barre/kinema/issues");
    }

    #[test]
    fn version_is_sanitised() {
        assert!(url(0, "1.0&x=<script>").ends_with("version=1.0xscript"));
    }
}

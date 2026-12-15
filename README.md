# Kinema

Fond d'écran vidéo pour Windows 11, conçu pour consommer le moins possible de processeur, de mémoire et de batterie.
Écrit en Rust, sans navigateur embarqué : le décodage vidéo passe par Media Foundation (carte graphique).

## Fonctions

- Vidéo en fond d'écran, derrière les icônes, sur un ou plusieurs écrans
- Dossier de vidéos, lecture **aléatoire sans répétition**, changement automatique toutes les N minutes (1 min à 2 h)
- Même vidéo sur tous les écrans, ou un dossier différent par écran
- Pause automatique : application en plein écran, batterie, session verrouillée / écran éteint (chaque option se désactive)
- Muet par défaut, son activable
- Lancement au démarrage de Windows (option)
- Tout se règle depuis l'icône de la barre des tâches ; réglages dans `%APPDATA%\kinema\config.json`

Formats : mp4, m4v, mov, wmv, avi, mkv (selon les codecs installés dans Windows ; H.264 / H.265 recommandés).

## Compiler

```
cargo build --release
```

Le binaire est `target/release/kinema.exe`. GitHub Actions le compile et l'enregistre à chaque push (onglet Actions) ; un tag `vX.Y.Z` crée une release.

## État

Version 0.1 : première base. Les tests automatiques couvrent les réglages et le tirage aléatoire ; l'affichage derrière les icônes et la lecture vidéo doivent encore être validés sur un vrai PC Windows 11.

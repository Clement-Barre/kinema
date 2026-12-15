# Kinema

<img src="assets/icon-256.png" width="96" align="right" alt="Logo Kinema">

Fond d'écran vidéo pour Windows 11, conçu pour consommer le moins possible de processeur, de mémoire et de batterie.
Écrit en Rust, sans navigateur embarqué : la vidéo est décodée par la carte graphique (Media Foundation) et dessinée avec Direct3D 11.

## Installer

1. Dans **Releases**, télécharge `KinemaSetup-X.Y.Z.exe` et lance-le (pas besoin de droits administrateur).
2. Windows affiche « Windows a protégé votre PC » (le fichier n'est pas signé) : **Informations complémentaires**, puis **Exécuter quand même**.
3. Kinema s'ouvre : ajoute un dossier ou une vidéo, clique sur une miniature. C'est tout.

Kinema se retrouve ensuite dans le menu Démarrer. L'icône près de l'horloge (flèche ^ si elle est cachée) : clic gauche pour ouvrir la galerie, clic droit pour vidéo suivante, pause ou quitter.
Une version portable (`kinema-X.Y.Z-portable.exe`, sans installation) est aussi fournie.

## Fonctions

- Galerie avec miniatures : dossiers et vidéos de ta bibliothèque
- Vidéo fixe en boucle, ou dossier en **lecture aléatoire sans répétition** (changement toutes les 1 min à 2 h)
- Même fond sur tous les écrans, ou un fond par écran
- Pause automatique : application en plein écran, batterie, session verrouillée / écran éteint
- Muet par défaut, son activable ; lancement avec Windows (option)
- Formats : mp4, m4v, mov, wmv, avi, mkv (H.264 / H.265 recommandés)

## Comment c'est fait

- `kinema.exe --engine` : le **moteur**, toujours léger (fenêtres derrière les icônes, lecteur, icône près de l'horloge).
- `kinema.exe` : la **galerie** (Slint), un programme à part qui ne consomme plus rien une fois fermé. Elle écrit les réglages (`%APPDATA%\kinema\config.json`) et prévient le moteur.
- Journal : `%APPDATA%\kinema\kinema.log` (Réglages > Dépannage > Ouvrir le journal).

## Compiler

```
cargo build --release
```

GitHub Actions compile, teste et fabrique l'installeur (Inno Setup) à chaque push. Sur `main`, une release est créée dès que la version du `Cargo.toml` est nouvelle ; ses notes viennent de `docs/notes/vX.Y.Z.md`.

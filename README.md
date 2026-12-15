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

## Installer

1. Télécharge `kinema-vX.Y.Z-windows-x64.exe` dans la page **Releases** et lance-le.
2. Windows affiche « Windows a protégé votre PC » (le fichier n'est pas signé) : clique sur **Informations complémentaires**, puis **Exécuter quand même**.
3. Au premier lancement, choisis ton dossier de vidéos (les sous-dossiers sont lus aussi).
4. Kinema vit dans la barre des tâches : si l'icône n'est pas visible, clique sur la flèche ^ près de l'horloge.

Si rien ne s'affiche : clic droit sur l'icône, **Compatibilité du bureau**, essaie la méthode 1 puis la 2. **Ouvrir le journal** donne le détail (`%APPDATA%\kinema\kinema.log`).

## Compiler

```
cargo build --release
```

Le binaire est `target/release/kinema.exe`. GitHub Actions le compile et l'enregistre à chaque push (onglet Actions) ; un tag `vX.Y.Z` crée une release.

## État

Version 0.1.1 : journal de diagnostic, choix de la méthode d'accrochage au bureau, sous-dossiers, messages d'erreur visibles. Les tests automatiques couvrent les réglages et le tirage aléatoire ; l'affichage derrière les icônes et la lecture vidéo doivent encore être validés sur un vrai PC Windows 11.

# Kinema

<img src="assets/icon-256.png" width="96" align="right" alt="Logo Kinema">

Fond d'écran vidéo pour **Windows 11**, conçu pour consommer le moins possible de processeur, de mémoire et de batterie.
Écrit en Rust, sans navigateur embarqué : la vidéo est décodée par la carte graphique (Media Foundation) et dessinée avec Direct3D 11.

[**Télécharger la dernière version**](https://github.com/Clement-Barre/kinema/releases/latest) · [Notes de version](docs/notes)

## Installer

1. Va sur la page [Releases](https://github.com/Clement-Barre/kinema/releases/latest) et télécharge **`KinemaSetup-X.Y.Z.exe`** (la section « Assets »).
2. Lance-le. Pas besoin de droits administrateur : Kinema s'installe dans ton profil.
3. Windows affiche **« Windows a protégé votre PC »**, car le fichier n'est pas signé. Clique sur **Informations complémentaires**, puis **Exécuter quand même**.
4. Suis l'assistant. Tu peux cocher « Lancer Kinema avec Windows » pour que le fond revienne tout seul à chaque démarrage.

Une version portable (`kinema-X.Y.Z-portable.exe`, sans installation) est aussi fournie dans les mêmes fichiers.

**Prérequis** : Windows 11, 64 bits. Des vidéos en mp4, m4v, mov, wmv, avi ou mkv (H.264 ou H.265 recommandés).

## Premiers pas

1. Au premier lancement, la galerie s'ouvre. Clique sur **Ajouter un dossier** (ou une vidéo seule) et choisis l'endroit où tu ranges tes vidéos. Les sous-dossiers sont lus aussi.
2. Clique sur une miniature : la vidéo devient ton fond d'écran, derrière les icônes du bureau.
3. Ferme la galerie quand tu veux. Le fond continue de tourner grâce à l'icône de Kinema près de l'horloge (clique sur la flèche ^ si elle est cachée).

### L'icône près de l'horloge

- **Clic gauche** : ouvre la galerie.
- **Clic droit** : vidéo suivante, pause, ou **Quitter Kinema**.

Quitter Kinema rend ton fond d'écran Windows habituel.

### Lecture aléatoire

Choisis un dossier, ou **Toutes les vidéos**, comme source. Kinema change de vidéo à l'intervalle réglé (de 1 minute à 2 heures) et ne rejoue une vidéo qu'après être passé par toutes les autres. **Vidéo suivante** (galerie ou icône) change tout de suite.

En haut de la galerie, **À l'écran** montre la vidéo en cours ; sa miniature est aussi entourée de bleu. Les titres sont tirés des noms de fichiers (« arceus-pokemon.3840x2160.mp4 » devient « Arceus pokemon ») tant que tu ne les renommes pas.

### Gérer ses vidéos

Au survol d'une miniature :

- le **crayon** renomme la vidéo (seul le nom affiché dans Kinema change, jamais le fichier) ;
- l'**œil** l'exclut de la lecture aléatoire (elle reste dans la galerie et peut toujours être choisie à la main).

### Playlists

Une playlist regroupe des vidéos d'un même thème (Planètes, Jeux, Nature…) pour les lire en aléatoire.

1. Clique sur le **+** à côté de « Playlists » dans la colonne de gauche et donne-lui un nom.
2. Dans la galerie, survole une miniature et clique sur le bouton **liste avec un +** pour l'ajouter à une playlist (tu peux aussi en créer une à ce moment-là). Une vidéo peut être dans plusieurs playlists.
3. Ouvre la playlist dans la colonne de gauche, puis clique sur **Lire la playlist en aléatoire**.

Dans une playlist, le bouton de chaque miniature retire la vidéo de la playlist (le fichier n'est jamais touché). **Renommer** et **Supprimer** sont en haut de la galerie. Une vidéo exclue de l'aléatoire (œil) reste ignorée dans les playlists, et une vidéo déplacée ou supprimée sur le disque est simplement sautée.

## Réglages

- **Écrans** : même fond sur tous les écrans, ou un fond par écran.
- **Pauses automatiques** : application en plein écran, batterie, session verrouillée ou écran éteint, et bureau entièrement caché par des fenêtres (écran par écran). La vidéo s'arrête et le processeur se repose.
- **Économies** : une seule lecture quand plusieurs écrans montrent la même vidéo ; réglage du nombre d'images par seconde (cadence de la vidéo, 30 ou 15).
- **Son** : muet par défaut, activable.
- **Démarrage** : lancement avec Windows.
- **Mises à jour** : voir ci-dessous.
- **Compatibilité du bureau** et bouton pour ouvrir le journal.

## Mises à jour

Kinema cherche une nouvelle version une fois par jour, en silence, à partir de 9 h (ou dès que possible si le PC était éteint). Quand il en trouve une, une bulle près de l'horloge et un bandeau dans la galerie te le disent : clique sur **Installer**, Kinema se ferme, se met à jour et revient tout seul. **Réglages > Mises à jour** permet de vérifier à la main ou de couper la recherche automatique.

## Désinstaller

**Paramètres Windows > Applications > Applications installées > Kinema > Désinstaller.**
Tes réglages restent dans `%APPDATA%\kinema` ; supprime ce dossier pour repartir de zéro.

## Un problème, une idée ?

Dans Kinema, l'onglet **Retours** ouvre GitHub avec le bon formulaire : *Signaler un problème*, *Proposer une idée*, ou voir ce que les autres ont déjà écrit. Il faut un compte GitHub gratuit. Kinema n'envoie rien tout seul : seul le numéro de version est pré-rempli.

Tu peux aussi ouvrir directement une [issue](https://github.com/Clement-Barre/kinema/issues/new/choose).

### Dépannage rapide

| Symptôme | Piste |
|---|---|
| Écran noir ou fond qui ne démarre pas | Vérifie que la vidéo est en H.264 ou H.265. Ouvre le journal (Réglages > Ouvrir le journal, en bas) : le message d'erreur y est. |
| La vidéo s'est arrêtée toute seule | Une pause automatique est active (plein écran, batterie, verrouillage, bureau caché par des fenêtres). Regarde les réglages de pause. |
| Windows bloque l'installeur | Normal, le fichier n'est pas signé : *Informations complémentaires > Exécuter quand même*. |
| La recherche de mise à jour échoue | Vérifie ta connexion. Sinon, télécharge l'installeur sur la page Releases et lance-le par-dessus. |
| Les icônes du bureau ont disparu ou sont devant la vidéo | Quitte puis relance Kinema. Si le problème persiste, ouvre une *issue* avec le journal. |

Le journal est dans `%APPDATA%\kinema\kinema.log` (bouton « Ouvrir le journal » dans l'onglet Retours). Pour signaler un bug, joins-le à ton retour : il ne contient que des noms de vidéos et des messages techniques, mais les retours sont publics, relis-le avant de l'envoyer.

## Comment c'est fait

- `kinema.exe --engine` : le **moteur**, toujours léger (fenêtres derrière les icônes, lecteur, icône près de l'horloge, minuteurs et pauses).
- `kinema.exe` : la **galerie** ([Slint](https://slint.dev)), un programme à part qui ne consomme plus rien une fois fermé. Elle écrit les réglages (`%APPDATA%\kinema\config.json`) et prévient le moteur. Le moteur écrit `state.json` (vidéo en cours).
- Code : `src/app.rs` (moteur), `src/render.rs` (vidéo + Direct3D 11), `src/wallpaper.rs` (accrochage au bureau), `src/gallery.rs` et `ui/app.slint` (galerie), `src/update.rs` (mises à jour).

## Compiler

Il faut [Rust](https://rustup.rs) (édition 2024) sous Windows.

```powershell
cargo test
cargo build --release
```

L'exécutable est dans `target\release\kinema.exe`. Pour tester, quitte d'abord un Kinema déjà installé.

Pour vérifier l'interface sans ouvrir de fenêtre, ce test dessine chaque écran de la galerie en image (format PPM) dans le dossier indiqué :

```powershell
$env:KINEMA_SNAPSHOTS="C:\temp"; cargo test ui_snapshots -- --ignored
```

## Contribuer

Les contributions sont bienvenues. Ouvre une *issue* pour discuter d'un changement, puis une *pull request* depuis une branche. Avant de fusionner, lance les tests et la compilation (`cargo test`, `cargo build --release`).

### Publier une version (mainteneur)

1. Monter `version` dans `Cargo.toml`.
2. Écrire les notes dans `docs/notes/vX.Y.Z.md`.
3. Fusionner dans `main`, puis, depuis `main` à jour :

```powershell
powershell -ExecutionPolicy Bypass -File scripts\publier-local.ps1 -Publier
```

Le script teste, compile, fabrique l'installeur (Inno Setup, `installer/kinema.iss`) et crée la release sur GitHub. Sans `-Publier`, il s'arrête après l'installeur, dans `dist\`. Les workflows GitHub Actions restent disponibles en lancement manuel.

## Licence

[MIT](LICENSE)

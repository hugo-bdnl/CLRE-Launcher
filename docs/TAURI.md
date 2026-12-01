# Version 3 : Tauri (Rust + WebView2)

Réécriture en cours de CLRE-Launcher pour consommer beaucoup moins de mémoire, en gardant
l'interface et les thèmes CSS.

## Organisation

| Dossier | Rôle |
|---|---|
| `src-tauri/` | Cœur en Rust : lecture des bibliothèques, lancement, préférences, thèmes, barre des tâches |
| `ui/` | Interface (HTML/CSS/JS), reprise de `src/renderer/` ; `ui/bridge.js` remplace le preload Electron |
| `src/` | Ancienne version Electron, gardée comme référence le temps du portage |

La différence clé : **fermer la fenêtre détruit la vue web**. Dans la barre des tâches, il ne reste
que le cœur Rust, qui surveille le jeu Steam en cours en lisant le registre (aucun programme externe lancé).

## Mesures (même PC, même bibliothèque de 44 jeux)

| | Electron 2.0 | Tauri (prototype) |
|---|---|---|
| Exécutable | 114 Mo | 4,7 Mo |
| Fenêtre ouverte | ~645 Mo, 6 processus | ~395 Mo, 7 processus (dont 6 WebView2) |
| Dans la barre des tâches | ~645 Mo (fenêtre seulement cachée) | **12 Mo, 1 processus** |
| Lecture de la bibliothèque Steam | — | 22 ms |

Mémoire « working set » relevée avec `tasklist`, version optimisée (`--release`).

## Lancer

```powershell
cd src-tauri
cargo run              # version de développement
cargo run -- --hidden  # démarre directement dans la barre des tâches
cargo build --release  # exe optimisé : src-tauri\target\release\clre-launcher.exe
```

Tests :

```powershell
cd src-tauri
cargo test                                            # tests unitaires
cargo test --release -- --ignored --nocapture          # lit la vraie bibliothèque Steam du PC
.\target\debug\clre-launcher.exe --self-test           # parcourt toutes les vues, puis ferme la fenêtre
```

Les préférences sont lues dans `%APPDATA%\launcher\prefs.json`, comme la version Electron :
favoris, affichage et thème sont repris.

## Retiré par rapport à la version 2

Amis, soirées entre amis, mesure des performances en jeu, magasin Steam intégré (avec liste de
souhaits, promos et jeux gratuits Epic), story récap avec export vidéo, statut Discord.

## Portage : état

- [x] Steam : bibliothèque, temps de jeu, collections, favoris, visuels locaux, lancer / installer / désinstaller
- [x] Jeu Steam en cours (registre)
- [x] Thèmes intégrés et de la communauté (choix, jeux de couleurs, options)
- [x] Préférences, affichage, teinte du jeu affiché
- [ ] Clé Steam Web API (jeux possédés jamais lancés)
- [ ] Epic, GOG, Ubisoft, EA, Xbox, Battle.net, Riot, Amazon, itch.io, jeux ajoutés à la main
- [ ] Jeux en cours hors Steam (liste des processus via l'API Windows, sans `tasklist`)
- [ ] Succès, captures, actualités, sessions, journal, stockage, téléchargements
- [ ] Installation GOG / Epic sans leur launcher
- [ ] Sauvegardes, réticule, infos en jeu, raccourcis, notifications, démarrage avec Windows
- [ ] Matière Mica des thèmes, barre de titre intégrée, catalogue de thèmes, mises à jour

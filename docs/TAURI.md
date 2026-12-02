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
que le cœur Rust, qui surveille les jeux en cours (registre pour Steam, liste des processus via l'API
Windows pour les autres), sans lancer aucun programme externe.

## Mesures (même PC, bibliothèque de 54 jeux : Steam, Epic, Riot)

| | Electron 2.0 | Tauri (prototype) |
|---|---|---|
| Exécutable | 114 Mo | 6,8 Mo |
| Fenêtre ouverte (accueil) | ~645 Mo, 6 processus | ~395 Mo, 6 processus (dont 5 WebView2) |
| Pic en parcourant toutes les pages | — | ~650 Mo (version debug) |
| Dans la barre des tâches, démarré caché | ~645 Mo (fenêtre seulement cachée) | **14 Mo, 1 processus** (17 Mo après lecture de la bibliothèque) |
| Dans la barre des tâches, après fermeture de la fenêtre | — | 35 Mo, 1 processus (WebView2 garde ses DLL chargées) |
| CPU dans la barre des tâches | — | < 1 s sur 2 min |
| Lecture de la bibliothèque Steam | — | 23 ms (+ 6 à 67 ms pour les succès) |
| Lecture des autres plateformes | — | 70 à 130 ms (sans PowerShell) |
| Pages secondaires | — | < 1 ms à 250 ms au premier affichage (réseau), < 11 ms ensuite |

Mémoire « working set » relevée avec `tasklist`, version optimisée (`--release`) sauf mention.
Temps des pages : `cargo test --release -- --ignored --nocapture perf_pages` (src-tauri/src/bench.rs).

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
cargo test --release -- --ignored --nocapture          # lit les vraies bibliothèques du PC (Steam et autres)
.\target\debug\clre-launcher.exe --self-test           # parcourt toutes les vues, puis ferme la fenêtre
```

Les préférences sont lues dans `%APPDATA%\launcher\prefs.json`, comme la version Electron :
favoris, affichage et thème sont repris. La connexion Epic (Legendary) est reprise aussi ; la connexion GOG
est à refaire une fois (le jeton est maintenant chiffré directement par Windows, DPAPI).

## Retiré par rapport à la version 2

Amis, soirées entre amis, mesure des performances en jeu, magasin Steam intégré (avec liste de
souhaits, promos et jeux gratuits Epic), story récap avec export vidéo, statut Discord.

## Portage : état

- [x] Steam : bibliothèque, temps de jeu, collections, favoris, visuels locaux, lancer / installer / désinstaller
- [x] Jeu Steam en cours (registre)
- [x] Thèmes intégrés et de la communauté (choix, jeux de couleurs, options)
- [x] Préférences, affichage, teinte du jeu affiché
- [ ] Clé Steam Web API (jeux possédés jamais lancés)
- [x] Epic, GOG, Ubisoft, EA, Xbox, Battle.net, Riot, Amazon, itch.io, jeux ajoutés à la main (lecture)
- [x] Lancement par plateforme, doublons Steam / éditeur masqués, visuels (cache + recherche en ligne)
- [x] Jeux en cours hors Steam (liste des processus via l'API Windows, sans `tasklist`) et temps de jeu mesuré (sessions.json)
- [x] Gestion des jeux : ajouter / retirer un jeu à la main, options de lancement (arguments, applis à ouvrir ou
      fermer avant), jaquette perso, raccourci Bureau (`--play=<clé>`, instance unique qui reçoit la demande)
- [x] Historique : sessions, journal (sessions + succès + captures), récap, stockage par disque
- [x] Fiche Steam : succès lus en local (appcache/stats, sans clé) avec % mondiaux, actualités (+ accueil),
      captures F12, mods Workshop ; Web API avec clé si le jeu n'a jamais été lancé sur ce PC
- [x] Fiche enrichie : page magasin (description, trailers, captures, config requise), config du PC lue dans
      le registre (sans PowerShell), durée HowLongToBeat, vitrine des succès rares (rarity.json, 7 jours)
- [x] Installation GOG / Epic sans leur launcher : connexion (fenêtre privée ou code collé), file avec pause /
      reprise / annulation, installateur GOG en silencieux avec une seule autorisation Windows (le launcher se
      relance lui-même en administrateur, sans PowerShell), Epic via Legendary (téléchargé et vérifié par SHA-256),
      désinstallation, mises à jour Epic
- [ ] Mises à jour GOG (comparaison des builds)
- [ ] Sauvegardes, réticule, infos en jeu, raccourcis, notifications, démarrage avec Windows
- [ ] Matière Mica des thèmes, barre de titre intégrée, catalogue de thèmes, mises à jour

# OBS Studio en Rust

Réécriture d'OBS Studio en Rust, en partant du cœur (`libobs`) et en gardant
une compatibilité stricte avec les fichiers d'OBS : une collection de scènes,
un profil ou un `.ini` lus puis réenregistrés par le moteur Rust ressortent
**identiques à l'octet près**.

> État : phase 1 terminée (fondations de libobs), phase 2 en cours (signaux,
> propriétés et moteur de sources faits ; raccourcis et modules à venir). Pas
> encore d'interface ni de rendu : voir la [feuille de route](#feuille-de-route).

## Performances

![Facteur d'accélération par rapport au C d'OBS](docs/benchmarks.svg)

Mesuré contre le **vrai code C d'OBS** (fichiers de `libobs/` de ce dépôt,
compilés tels quels avec jansson 2.14.1, comme dans OBS), sur les mêmes
données. Détails, conditions et méthode : [BENCHMARKS.md](BENCHMARKS.md).

## Ce qui est porté

| Crate | Remplace | Contenu |
|---|---|---|
| `obs-util` | `util/platform.c`, `util/dstr.c` (en partie) | nombres formatés et lus comme le C (`%.17g`, `%g`, `strtoll`, `strtod`, dtoa de jansson), écriture « sûre » des fichiers (`.tmp`, puis `.bak`) |
| `obs-data` | `obs-data.c` | réglages `obs_data` : valeurs utilisateur, par défaut et autoselect, `apply`, `get_defaults`, vecteurs, fréquences d'images, JSON compatible jansson (clés en double refusées, mêmes échappements, mêmes réels) |
| `obs-config` | `util/config-file.c` | fichiers `.ini` : même analyse ligne par ligne (espaces non retirés, `#`, échappements `\n` `\r` `\\`), valeurs par défaut, BOM sous Windows |
| `obs-scene` | `obs.c` (chargement et sauvegarde des sources), `obs-scene.c` (éléments) | modèle typé des collections : sources, filtres, scènes, groupes, éléments avec transformations et coordonnées relatives d'OBS 31 (calculs `f32` dans le même ordre que le C), migration `monitoring_enabled` d'OBS 33 |
| `obs-callback` | `callback/decl.c`, `calldata.c`, `signal.c`, `proc.c` | déclarations analysées comme le lexer et le parseur de libobs (mêmes acceptations, mêmes refus), `calldata` typé, signaux sans verrou pendant les rappels (déconnexion depuis un rappel comprise), procédures |
| `obs-properties` | `obs-properties.c` | propriétés des sources : tous les types (nombres, textes, chemins, listes, couleurs, polices, boutons, groupes, fréquences d'images…), noms uniques dans tout l'arbre, recherche dans les groupes, rappels `modified` appelés dans le même ordre que le C |
| `obs-source` | `obs-source.c`, `obs.c` (registre et sources) | registre des types (mêmes règles d'enregistrement et identifiants versionnés `id_vN`), sources avec leurs 40 signaux, filtres, réglages relus par les signaux, chargement en deux temps (création puis chargement, pour que les scènes retrouvent leurs éléments), enregistrement ; scènes et groupes intégrés ; un type inconnu garde ses réglages tels quels |
| `obs-cli` | — | outil `obs-rs` (ci-dessous) |
| `obs-bench` | — | bancs d'essai et tests de parité contre le C d'OBS |

## Garanties vérifiées

- **Parité avec le C** (`cargo test -p obs-bench --release`) : le moteur Rust et
  libobs, compilés côte à côte, produisent les mêmes octets sur une collection
  complète, sur les échappements de chaînes et sur des centaines de milliers de
  réels de toutes magnitudes (`PARITY_REALS=1000000` pour une passe longue), et
  lisent les mêmes valeurs dans des `.ini` piégeux.
- **Fichiers réels d'OBS** : `obs-rs verify` relit et réécrit des fichiers
  produits par OBS (collections de scènes, `service.json`, encodeurs,
  `basic.ini`, `global.ini`, `user.ini`) à l'identique, et repasse chaque
  source et chaque élément de scène par le modèle typé sans aucun écart.
  Les collections passent aussi par le moteur de sources (registre, création,
  filtres, chargement puis enregistrement) et ressortent identiques.
- **Parité des signaux et des propriétés** : les 125 déclarations de signaux et
  de procédures du dépôt, puis 1 000 000 de variantes générées, donnent la même
  analyse que libobs (`PARITY_DECLS`) ; 5 000 scénarios aléatoires de
  propriétés (400 000 opérations, groupes imbriqués, rappels) donnent le même
  arbre que `obs-properties.c` après chaque opération (`PARITY_PROPS`).
- Aucun `unsafe` dans le moteur (interdit dans le workspace) ; seul le banc
  d'essai en utilise, pour appeler le C.

## Défauts du C relevés en chemin

Le portage, comparé au C sur des millions d'entrées, a fait apparaître des
défauts de libobs. Le moteur Rust ne les reproduit pas :

- `callback/decl.c` lit une variable non initialisée quand une déclaration ne
  commence pas par un nom, et appelle `strcmp(NULL, …)` (plantage) quand le nom
  de la fonction n'en est pas un mais qu'une parenthèse suit. Le Rust refuse
  ces déclarations.
- `obs-properties.c` perd de la mémoire quand on remplace l'URL d'un bouton ou
  le filtre d'un chemin d'enregistrement, garde des pointeurs que les rappels
  de `obs_properties_apply_settings` peuvent invalider, et écrit hors du
  tableau quand on insère dans une liste au-delà de sa fin.

## Utilisation

```sh
cd rust
cargo build --release
./target/release/obs-rs scenes  ~/AppData/Roaming/obs-studio/basic/scenes/MaCollection.json
./target/release/obs-rs verify  ~/AppData/Roaming/obs-studio/basic/scenes/*.json
./target/release/obs-rs ini     ~/AppData/Roaming/obs-studio/basic/profiles/MonProfil/basic.ini Video
./target/release/obs-rs diff    a.json b.json
```

`verify` et `diff` n'affichent que des chemins, jamais de valeurs : on peut les
lancer sur des fichiers qui contiennent une clé de stream.

## Feuille de route

1. **Fondations de libobs** — réglages, `.ini`, collections de scènes, outil de vérification, bancs d'essai. *Fait.*
2. **Moteur de sources** — signaux et procédures, propriétés (`obs-properties.c`), registre des types de sources et cycle de vie : *faits*. Raccourcis (`obs-hotkey.c`) et chargement des modules : *à venir*.
3. **Audio** — mixage 48 kHz par blocs de 1024 échantillons (`obs-audio.c`), volumes, balance, pistes, surveillance, filtres audio de base.
4. **Vidéo** — rendu des scènes sur GPU avec `wgpu` (transformations, rognage, cadres, modes de fusion, filtres de mise à l'échelle), plusieurs canevas (horizontal et vertical).
5. **Sortie** — encodeurs (matériels et x264 via FFmpeg), enregistrement, streaming RTMP/SRT/WHIP, tampon de relecture.
6. **Plugins intégrés** — captures (écran, fenêtre, jeu, webcam, audio), source navigateur, et des fonctions de diffusion prêtes à l'emploi inspirées de StreamElements (alertes, widgets, chat), recodées de zéro.
7. **Interface** — nouvelle interface, en s'appuyant sur une analyse de l'ergonomie de Streamlabs Desktop (ce qui marche, ce qui manque) pour faire mieux.

Prévu aussi : porter au bit près la branche approchée « BF96 » de dtoa pour les
rares égalités parfaites entre deux écritures d'un réel (voir
[BENCHMARKS.md](BENCHMARKS.md#remarques)).

## Licence

GPL-2.0-or-later, comme OBS Studio.

# OBS Studio en Rust

Réécriture d'OBS Studio en Rust, en partant du cœur (`libobs`) et en gardant
une compatibilité stricte avec les fichiers d'OBS : une collection de scènes,
un profil ou un `.ini` lus puis réenregistrés par le moteur Rust ressortent
**identiques à l'octet près**.

> État : phases 1 et 2 terminées (fondations de libobs ; signaux, propriétés,
> moteur de sources, raccourcis clavier et modules). Pas encore d'audio,
> d'interface ni de rendu : voir la [feuille de route](#feuille-de-route).

## Performances

![Facteur d'accélération par rapport au C d'OBS](docs/benchmarks.svg)

Mesuré contre le **vrai code C d'OBS** (fichiers de `libobs/` de ce dépôt,
compilés tels quels avec jansson 2.14.1, comme dans OBS), sur les mêmes
données. Détails, conditions et méthode : [BENCHMARKS.md](BENCHMARKS.md).

## Ce qui est porté

| Crate | Remplace | Contenu |
|---|---|---|
| `obs-util` | `util/platform.c`, `util/dstr.c` (en partie), `util/text-lookup.c` | nombres formatés et lus comme le C (`%.17g`, `%g`, `strtoll`, `strtod`, dtoa de jansson), écriture « sûre » des fichiers (`.tmp`, puis `.bak`), traductions `locale/*.ini` lues comme le lexer de libobs |
| `obs-data` | `obs-data.c` | réglages `obs_data` : valeurs utilisateur, par défaut et autoselect, `apply`, `get_defaults`, vecteurs, fréquences d'images, JSON compatible jansson (clés en double refusées, mêmes échappements, mêmes réels) |
| `obs-config` | `util/config-file.c` | fichiers `.ini` : même analyse ligne par ligne (espaces non retirés, `#`, échappements `\n` `\r` `\\`), valeurs par défaut, BOM sous Windows |
| `obs-scene` | `obs.c` (chargement et sauvegarde des sources), `obs-scene.c` (éléments) | modèle typé des collections : sources, filtres, scènes, groupes, éléments avec transformations et coordonnées relatives d'OBS 31 (calculs `f32` dans le même ordre que le C), migration `monitoring_enabled` d'OBS 33 |
| `obs-callback` | `callback/decl.c`, `calldata.c`, `signal.c`, `proc.c` | déclarations analysées comme le lexer et le parseur de libobs (mêmes acceptations, mêmes refus), `calldata` typé, signaux sans verrou pendant les rappels (déconnexion depuis un rappel comprise), procédures |
| `obs-properties` | `obs-properties.c` | propriétés des sources : tous les types (nombres, textes, chemins, listes, couleurs, polices, boutons, groupes, fréquences d'images…), noms uniques dans tout l'arbre, recherche dans les groupes, rappels `modified` appelés dans le même ordre que le C |
| `obs-source` | `obs-source.c`, `obs.c` (registre et sources) | registre des types (mêmes règles d'enregistrement et identifiants versionnés `id_vN`), sources avec leurs 40 signaux, filtres, réglages relus par les signaux, chargement en deux temps (création puis chargement, pour que les scènes retrouvent leurs éléments), enregistrement ; scènes et groupes intégrés ; un type inconnu garde ses réglages tels quels |
| `obs-hotkey` | `obs-hotkey.c`, `obs-hotkey-name-map.c` | raccourcis : enregistrement (interface, sources, sorties, encodeurs, services), paires, combinaisons chargées et enregistrées dans les mêmes tableaux JSON, modificateurs stricts, rappels et signaux appelés hors verrou, fil de lecture du clavier, noms des 636 touches et table des codes virtuels Windows |
| `obs-platform` | `obs-windows.c` (clavier) | lecture de l'état des touches et noms localisés des touches sous Windows ; la seule autre crate qui appelle le système (`unsafe` limité aux appels Win32) |
| `obs-module` | `obs-module.c`, `get_plugin_info` | découverte des modules sur le disque (dossiers `%module%`, préfixe `lib`, dossier de données), reconnaissance des plugins par leur export `obs_module_load` (lecture du PE en Rust, sans charger la DLL), `manifest.json`, traductions des modules, listes sûre, désactivée et de base, décisions de chargement dans l'ordre du C ; les modules sont des types Rust, les plugins natifs sont recensés mais jamais exécutés |
| `obs-audio` | `obs-audio.c`, `media-io/audio-io.c`, audio d'`obs-source.c` | moteur audio : réception des échantillons et recalage des horodatages (lissage sous 70 ms, sauts au-delà de 2 s), tampons d'entrée, mise en tampon globale jusqu'à 45 tics ou fixe, actions de volume datées à l'échantillon près, sourdine, appuyer-pour-parler et appuyer-pour-couper avec leurs délais, balance (loi du sinus), mono, six pistes, sorties bornées ou non, fil audio calé sur l'horloge |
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
- **Parité des raccourcis** : 5 000 scénarios aléatoires (1 000 000
  d'opérations : enregistrements, paires, chargements, touches enfoncées et
  relâchées, sauvegardes) donnent les mêmes rappels, les mêmes signaux et les
  mêmes JSON qu'`obs-hotkey.c` ; noms des touches et codes virtuels identiques.
  Une vraie collection (21 raccourcis de scènes et d'éléments) ressort
  identique après un passage par le moteur.
- **Parité des modules et des traductions** : les 2 387 fichiers de langue du
  dépôt (128 300 entrées) et des milliers de fichiers aléatoires donnent les
  mêmes entrées que `text-lookup.c` ; la découverte des modules est identique
  sur la vraie installation d'OBS et sur 300 arborescences aléatoires ; la
  reconnaissance des plugins donne la même réponse que `get_plugin_info` sur
  480 DLL réelles et 3 000 exécutables aléatoires (`PARITY_MODULES`,
  `PARITY_PE`, `PARITY_LOCALE`).
- **Parité du moteur audio** : 3 000 scénarios aléatoires (450 000 tics :
  1 à 5 sources, 44,1 ou 48 kHz, mono à 7.1, tampon variable ou fixe,
  volumes, sourdines, appuyer-pour-parler, balance, mono, pistes, décalages,
  horodatages qui sautent, reculent, s'arrêtent ou valent zéro) donnent
  1 465 035 sorties identiques **au bit près** à `obs-audio.c` et
  `audio-io.c`, avec le même état de tampon et des sources après chaque tic
  (`PARITY_AUDIO`).
- Aucun `unsafe` dans le moteur (interdit dans le workspace) ; seuls le banc
  d'essai (pour appeler le C) et `obs-platform` (appels Win32) en utilisent.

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
- `obs-hotkey.c` appelle le rappel de relâchement d'un raccourci qu'il vient de
  libérer (désenregistrement pendant qu'une touche est enfoncée), et modifie le
  nom et la description d'un raccourci sans prendre son verrou.
- `util/text-lookup.c` écrit hors de la mémoire allouée quand un fichier de
  langue se termine par une valeur réduite à un guillemet (`Clé="`).
- `obs-audio.c` (`add_audio_buffering`) recopie la fin d'un intervalle jamais
  initialisée quand aucun tic n'est ajouté au tampon. Le Rust garde la fin
  de l'intervalle courant.

D'autres bizarreries sont gardées, parce que des fichiers existants en
dépendent ou parce que le résultat visible doit rester le même :

- `obs-hotkey.c` garde les combinaisons vides (sa vérification teste un
  pointeur jamais nul) et range ses raccourcis avec un hachage faible (premier
  octet de l'identifiant) ;
- `text-lookup.c` prend l'espace qui suit `Clé ` comme valeur (`Clé = "x"`
  donne une espace) ;
- `get_plugin_info` rejette une DLL dont les exports sont dans la dernière
  section (il relit l'en-tête de section suivant, qui n'existe pas) ;
- `obs-module.c` prépare un essai en `.so` qu'il écrase aussitôt, sans effet ;
- dans libobs, `M_PI` est un `float` (`graphics/math-defs.h`) : les gains de
  balance sont calculés en simple précision, et le Rust fait de même pour
  sortir les mêmes bits.

Ce qui change sans changer le résultat : le C efface, copie et mixe les six
pistes de chaque source à chaque tic ; le Rust ne touche que les pistes
actives (ajouter +0 à un mixage ne change aucun bit) et n'alloue rien pendant
un tic.

## Utilisation

```sh
cd rust
cargo build --release
./target/release/obs-rs scenes  ~/AppData/Roaming/obs-studio/basic/scenes/MaCollection.json
./target/release/obs-rs verify  ~/AppData/Roaming/obs-studio/basic/scenes/*.json
./target/release/obs-rs ini     ~/AppData/Roaming/obs-studio/basic/profiles/MonProfil/basic.ini Video
./target/release/obs-rs diff    a.json b.json
./target/release/obs-rs modules "C:/Program Files/obs-studio"
```

`modules` liste les modules comme OBS les trouve (ancien dossier
`obs-plugins/64bit` et `%ProgramData%/obs-studio/plugins`) : plugin ou non,
dossier de données, nombre de langues, manifeste.

`verify` et `diff` n'affichent que des chemins, jamais de valeurs : on peut les
lancer sur des fichiers qui contiennent une clé de stream.

## Feuille de route

1. **Fondations de libobs** — réglages, `.ini`, collections de scènes, outil de vérification, bancs d'essai. *Fait.*
2. **Moteur de sources** — signaux et procédures, propriétés (`obs-properties.c`), registre des types de sources et cycle de vie, raccourcis clavier (`obs-hotkey.c`), modules et traductions (`obs-module.c`, `text-lookup.c`). *Fait.*
3. **Audio** — mixage par blocs de 1024 échantillons (`obs-audio.c`, `audio-io.c`), volumes, balance, pistes : *fait*. Restent les vumètres et les faders (`obs-audio-controls.c`), les filtres audio de base, l'audio des scènes et le rééchantillonnage.
4. **Vidéo** — rendu des scènes sur GPU avec `wgpu` (transformations, rognage, cadres, modes de fusion, filtres de mise à l'échelle), plusieurs canevas (horizontal et vertical).
5. **Sortie** — encodeurs (matériels et x264 via FFmpeg), enregistrement, streaming RTMP/SRT/WHIP, tampon de relecture.
6. **Plugins intégrés** — captures (écran, fenêtre, jeu, webcam, audio), source navigateur, et des fonctions de diffusion prêtes à l'emploi inspirées de StreamElements (alertes, widgets, chat), recodées de zéro.
7. **Interface** — nouvelle interface, en s'appuyant sur une analyse de l'ergonomie de Streamlabs Desktop (ce qui marche, ce qui manque) pour faire mieux.

Prévu aussi : porter au bit près la branche approchée « BF96 » de dtoa pour les
rares égalités parfaites entre deux écritures d'un réel (voir
[BENCHMARKS.md](BENCHMARKS.md#remarques)).

## Licence

GPL-2.0-or-later, comme OBS Studio.

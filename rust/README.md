# OBS Studio en Rust

Réécriture d'OBS Studio en Rust, en partant du cœur (`libobs`) et en gardant
une compatibilité stricte avec les fichiers d'OBS : une collection de scènes,
un profil ou un `.ini` lus puis réenregistrés par le moteur Rust ressortent
**identiques à l'octet près**.

> État : l'application s'ouvre sur la configuration d'OBS, compose les scènes
> sur le GPU, enregistre, diffuse, et reprend presque toutes les fonctions
> d'OBS, avec celles de Streamlabs et de StreamElements en plus (Windows
> seulement). Le détail, ligne par ligne, avec ce qui manque encore :
> [AUDIT.md](AUDIT.md).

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
| `obs-audio::controls` | `obs-audio-controls.c` | faders (courbes cubique, CEI et logarithmique) et vumètres (moyenne quadratique, crête échantillon, crête vraie suréchantillonnée cinq fois, refaite voie par voie à partir du SSE du C) |
| `obs-audio::filters` | `plugins/obs-filters` (gain, inversion de polarité, noise gate, compresseur, limiteur, expandeur, égaliseur trois bandes, suppression du bruit) | filtres audio, réglages et valeurs par défaut compris ; les filtres qui retiennent l'audio (suppression du bruit, par tranches de 10 ms) passent par des paquets horodatés comme dans le C, chaîne latérale du compresseur comprise |
| `obs-audio::rnnoise` | `plugins/obs-filters/rnnoise` (RNNoise de Xiph, version de 2020 compilée par OBS) | débruitage par réseau de neurones : FFT, détection de hauteur, couches denses et GRU, filtre en peigne, synthèse ; le modèle d'origine est généré depuis `rnn_data.c` |
| `obs-scene::transform` | `update_item_transform`, `calculate_bounds_data` | placement d'un élément dans le canevas : rognage, échelle, cadre (ajusté, couvrant, étiré…), rognage au cadre, alignement, rotation, cadre de sélection |
| `obs-scene::ops` | `OBSBasic_SceneItems.cpp`, `OBSBasicTransform.cpp`, `OBSBasicPreview.cpp` | menu Transformer (rotation, miroirs, ajuster, étirer, centrer, réinitialiser, copier et coller), fenêtre Transformer (alignement, type de cadre), souris dans l'aperçu (déplacer avec magnétisme, étirer, rogner, tourner) |
| `obs-video` | `obs-scene.c`, `obs-video.c` (composition), effets de libobs, `obs-filters`, `obs-transitions` | rendu des scènes sur le GPU avec `wgpu` : transformations, rognage, modes de fusion, mise à l'échelle, chemin sRGB linéaire, filtres et transitions portés en WGSL |
| `obs-chat` | — (docks de chat et d'activité de StreamElements) | multi-chat : Twitch lu sans compte (WebSocket IRC officiel), YouTube et TikTok lus par leur page publique, emotes 7TV, BetterTTV et FrankerFaceZ, follows et dons par StreamElements ou Streamlabs |
| `obs-app` | l'interface et les plugins Windows d'OBS | fenêtre `obs-rs-studio` (ci-dessous) |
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
- **Parité des faders et des vumètres** : 12 000 000 de conversions des trois
  courbes, 800 000 opérations de fader et 600 000 blocs audio mesurés
  (1 à 8 canaux, tailles quelconques, crête échantillon et crête vraie,
  valeurs extrêmes et NaN) donnent les mêmes bits qu'`obs-audio-controls.c`
  (`PARITY_CONTROLS`).
- **Parité des filtres audio** : les fichiers C d'`obs-filters` sont compilés
  tels quels (seuls les appels au reste du moteur sont remplacés) ; 32 000
  scénarios sur huit filtres (réglages tirés au hasard ou par défaut, de
  22,05 à 96 kHz, 1 à 8 canaux, réglages changés en cours de route, NaN
  compris), 768 000 blocs et 2 636 817 768 échantillons identiques au bit
  près (`PARITY_FILTERS`).
- **Parité de la suppression du bruit** : `noise-suppress-filter.c` et
  RNNoise, compilés tels quels, contre le port Rust : 2 000 scénarios
  (1 à 8 canaux, paquets de 0 à 2 047 échantillons, horodatages qui sautent,
  voix simulée, bruit, silences, NaN), 120 000 paquets dont 10 522 retenus
  par le filtre, et 206 496 757 échantillons identiques au bit près, avec
  les mêmes horodatages (`PARITY_NOISE`).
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
  sortir les mêmes bits ;
- l'expandeur et le compresseur ascendant élèvent au carré avec
  `powf(x, 2)` : la bibliothèque C de Windows s'écarte parfois d'une unité au
  dernier chiffre de `x * x`, et ce chiffre ressort dans le son. Le Rust
  appelle le même `powf` au lieu de multiplier ;
- l'égaliseur trois bandes calcule aussi ses coefficients avec ce `M_PI` en
  `float` ;
- RNNoise remet à zéro ses gains par fréquence avec
  `memset(g, 0, FREQ_SIZE)`, soit 481 octets au lieu de 481 réels ; sans
  effet, car les cases touchées sont réécrites juste après, et le Rust garde
  le comportement réel : les gains au-delà de 20 kHz gardent leur valeur
  de départ, zéro, et RNNoise coupe donc ces fréquences.

Ce qui change sans changer le résultat : le C efface, copie et mixe les six
pistes de chaque source à chaque tic ; le Rust ne touche que les pistes
actives (ajouter +0 à un mixage ne change aucun bit) et n'alloue rien pendant
un tic. Les filtres sautent les calculs dont le résultat est connu
d'avance (`powf(10, 0)` vaut exactement 1 ; une enveloppe nettement sous le
seuil donne un gain de 1) et appliquent le gain d'un échantillon à tous les
canaux d'un coup.

## Fenêtre

```sh
cd rust
cargo run --release -p obs-app      # ou target/release/obs-rs-studio.exe
```

`obs-rs-studio` ouvre la collection et le profil en cours d'OBS
(`%APPDATA%\obs-studio`) et y enregistre les changements dans le format
d'OBS : on passe de l'un à l'autre sans rien perdre. Ses propres réglages
(disposition, chat, compte) sont dans `%APPDATA%\obs-rs-studio`. À la
première ouverture, un parcours en pages (connexion, plateformes, matériel,
qualité, thème) prépare tout ; il se rouvre par le menu Outils.

Le style est celui d'OBS : thèmes d'OBS (Yami par défaut), police Open Sans,
docks, vumètres et curseurs d'OBS, plus la barre latérale de Streamlabs
Desktop. Les fenêtres et boîtes de dialogue sont de vraies fenêtres de
Windows.

- **Docks** : chaque bloc se glisse, s'empile, se détache dans une fenêtre,
  se masque ou se verrouille (menu Disposition, avec trois dispositions
  toutes prêtes).
- **Aperçu** : rendu réel des scènes ; déplacer, redimensionner, tourner et
  rogner à la souris, magnétisme, zoom, mode studio avec transitions, vue
  multiple, projecteurs, canevas vertical.
- **Sources** : toutes celles d'OBS sous Windows (écran, fenêtre, jeu,
  webcam, audio, navigateur, média, VLC, texte, diaporama…), avec leurs
  propriétés et leurs filtres audio et vidéo, VST compris.
- **Audio** : mixeur d'OBS, six pistes, écoute, et un volume par scène avec
  fondu.
- **Sorties** : enregistrement (MP4, MKV, MOV, FLV, hybride), diffusion
  (RTMP, RTMPS, SRT, RIST, WHIP), tampon de relecture, caméra virtuelle ;
  x264, NVENC, AMF et AV1 par le FFmpeg livré avec OBS.
- **Comme Streamlabs et StreamElements** : « Passer en direct » sur
  plusieurs plateformes, alertes et widgets servis en local, thèmes
  d'overlays, tableau de bord, moments forts, Collab Cam, bot de chat,
  demandes de musique.
- **Automatisation** : serveur obs-websocket (Stream Deck), scripts Lua et
  Python, raccourcis.
- **Plugins réécrits en Rust** : Move Transition, obs-shaderfilter,
  Composite Blur, Stroke Glow Shadow, Source Record, Source Clone,
  Downstream Keyer, Freeze Filter, Transition Table. Les DLL de plugins
  d'OBS ne sont pas chargées.

### Chat et activité

Deux blocs, détachables comme les autres :

- **Chat** : les chats de plusieurs chaînes dans un seul fil, avec badges,
  couleurs, emotes, bits et messages effacés par la modération ; recherche,
  options, et une ligne pour écrire et modérer avec le compte du site.
- **Activité** : abonnements, follows, dons, cadeaux, raids et annonces, avec
  des filtres par famille. Les 500 derniers événements restent d'un
  lancement à l'autre.

La lecture de Twitch, de YouTube et de TikTok ne demande pas de compte. Les
follows de Twitch et les dons arrivent par StreamElements ou Streamlabs.
Écrire, modérer, et lire le chat de Kick passent par le compte du site de
l'éditeur, dont le contrat est dans
[docs/compte-site.md](docs/compte-site.md) ; ce site n'est pas encore en
ligne. Instagram et X n'ouvrent pas leur chat.

Captures de vérification : `OBS_RS_SCREENSHOT=capture.png` enregistre la
fenêtre au bout de 4,5 s puis ferme, avec chaque bloc détaché dans
`capture_<bloc>.png`. Les variables suivantes servent pendant ces captures :

| Variable | Rôle |
|---|---|
| `OBS_RS_LAYOUT` | `streamlabs`, `mixeur`, ou `enregistree` pour reprendre la disposition gardée sans la modifier (OBS classique sinon). |
| `OBS_RS_CHAT` | Chaînes à suivre pendant la capture, par exemple `twitch:chaine1,twitch:chaine2`. |
| `OBS_RS_SHOT_DELAY` | Attente avant la capture, en millisecondes (4500 par défaut). |
| `OBS_RS_TRANSFORM` | Ouvre la fenêtre Transformer (capture de vérification). |
| `OBS_RS_PROPS` | Ouvre les propriétés de la source choisie (avec `OBS_RS_SELECT`). |
| `OBS_RS_DETACH` | Nom du bloc à détacher, par exemple `Mixeur audio`. |
| `OBS_RS_PAGE` | `stats` ou `reglages`. |

Une capture ne modifie jamais la disposition gardée.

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

État détaillé, fonction par fonction, comparé à OBS, Streamlabs et StreamElements : [AUDIT.md](AUDIT.md).

Ce qui reste :

- **Site du compte** : mettre en ligne le site décrit par
  [docs/compte-site.md](docs/compte-site.md), puis compiler avec son adresse
  (`OBS_RS_SITE`).
- **Essais réels** : RTMP, SRT et WHIP contre de vrais serveurs, vidéo
  multipiste de Twitch, actions YouTube.
- **Matériel** : QuickSync, effets vidéo et audio de NVIDIA.
- **Plugins** : en réécrire d'autres.
- **macOS et Linux**.

Prévu aussi : porter au bit près la branche approchée « BF96 » de dtoa pour les
rares égalités parfaites entre deux écritures d'un réel (voir
[BENCHMARKS.md](BENCHMARKS.md#remarques)).

## Licence

GPL-2.0-or-later, comme OBS Studio. Le port de RNNoise
(`crates/obs-audio/src/rnnoise`) reste sous la licence BSD de ses auteurs
(Jean-Marc Valin, Xiph.Org, Mozilla), reproduite dans
[`COPYING`](crates/obs-audio/src/rnnoise/COPYING).

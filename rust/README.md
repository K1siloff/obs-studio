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
| `obs-audio::controls` | `obs-audio-controls.c` | faders (courbes cubique, CEI et logarithmique) et vumètres (moyenne quadratique, crête échantillon, crête vraie suréchantillonnée cinq fois, refaite voie par voie à partir du SSE du C) |
| `obs-audio::filters` | `plugins/obs-filters` (gain, inversion de polarité, noise gate, compresseur, limiteur, expandeur, égaliseur trois bandes, suppression du bruit) | filtres audio, réglages et valeurs par défaut compris ; les filtres qui retiennent l'audio (suppression du bruit, par tranches de 10 ms) passent par des paquets horodatés comme dans le C ; la chaîne latérale du compresseur reste à brancher |
| `obs-audio::rnnoise` | `plugins/obs-filters/rnnoise` (RNNoise de Xiph, version de 2020 compilée par OBS) | débruitage par réseau de neurones : FFT, détection de hauteur, couches denses et GRU, filtre en peigne, synthèse ; le modèle d'origine est généré depuis `rnn_data.c` |
| `obs-scene::transform` | `update_item_transform`, `calculate_bounds_data` | placement d'un élément dans le canevas : rognage, échelle, cadre (ajusté, couvrant, étiré…), rognage au cadre, alignement, rotation, cadre de sélection |
| `obs-scene::ops` | `OBSBasic_SceneItems.cpp`, `OBSBasicTransform.cpp`, `OBSBasicPreview.cpp` | menu Transformer (rotation, miroirs, ajuster, étirer, centrer, réinitialiser, copier et coller), fenêtre Transformer (alignement, type de cadre), souris dans l'aperçu (déplacer avec magnétisme, étirer, rogner, tourner) |
| `obs-chat` | — (docks de chat et d'activité de StreamElements) | multi-chat : chat Twitch lu sans compte (WebSocket IRC officiel) avec badges, couleurs, emotes, bits, abonnements, réabonnements, abonnements offerts, raids, annonces, suppressions de modération ; emotes 7TV, BetterTTV et FrankerFaceZ (globales et de la chaîne) ; lecteur Kick écrit, connexion à refaire |
| `obs-app` | interface | fenêtre `obs-rs-studio` (ci-dessous) |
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
(`%APPDATA%\obs-studio`) sans rien y écrire.

Le style est celui d'OBS : couleurs du thème Yami
(`frontend/data/themes/Yami.obt`), police Open Sans d'OBS (licence OFL),
barres de titre des docks, vumètres et curseurs d'OBS. Seule la barre
latérale repliable vient de Streamlabs Desktop.

- **Barre latérale** repliable (50 ou 200 px, bouton sur toute la hauteur) :
  Éditeur, Mode studio, Statistiques, Disposition ; en bas Réglages, dossier
  d'OBS, code source.
- **Blocs déplaçables, comme dans OBS** : l'éditeur est fait de blocs
  (Aperçu, Scènes, Sources, Mixeur audio, Transitions de scène, Commandes,
  Statistiques). Chacun se glisse par son onglet pour être empilé avec un
  autre ou placé sur un bord, et les séparations se redimensionnent.
  - Un double-clic sur l'onglet, le menu de l'onglet ou un bloc lâché hors
    de la fenêtre le **détache** dans une vraie fenêtre de Windows,
    indépendante : elle a sa barre de titre, se redimensionne et peut
    aller sur un autre écran. La fermer remet le bloc dans la
    fenêtre principale.
  - Le menu **Disposition** propose trois dispositions toutes prêtes :
    OBS classique avec 5 blocs en bas (par défaut), Streamlabs, et grand
    mixeur à droite. L'aperçu, seul, n'a pas de barre de titre (clic droit
    pour la réafficher).
    Il permet aussi d'afficher ou masquer chaque bloc, et de **verrouiller**
    les blocs pour ne plus rien déplacer par erreur.
  - La disposition, avec la position et la taille des fenêtres détachées,
    est gardée dans `%APPDATA%\obs-rs-studio\disposition.json` et reprise au
    lancement suivant. `retain_tabs` d'egui_dock casse l'arbre quand le bloc
    retiré a un voisin qui est lui-même découpé : les blocs sont donc
    retirés un par un, et un fichier dont un bloc est détaché de la racine
    est ignoré.
- **Aperçu** : chaque élément est placé avec le calcul de transformation
  d'OBS. Images, couleurs, scènes imbriquées et groupes sont dessinés ; les
  captures montrent leur cadre ou leur point d'ancrage en attendant le
  moteur vidéo. Un clic choisit l'élément du dessus, le survol le souligne,
  et une barre sous l'aperçu donne sa position, sa taille, sa rotation et
  son rognage.
- **Mode studio** : aperçu et programme côte à côte, bouton de transition
  (et double-clic sur une scène). La transition enregistrée est indiquée ;
  le passage est immédiat tant que le moteur vidéo ne dessine pas les
  transitions.
- **Sources** : groupes repliables avec leur contenu, filtres de la source
  choisie, visibilité et verrou.
- **Mixeur** : disposition horizontale ou verticale, au choix dans la
  barre d'outils du mixeur (bouton ou menu Options), comme dans OBS 32,
  avec l'étiquette « Global » ou « Actif » de chaque source et le menu du
  nom (Filtres audio, Propriétés audio avancées). Le
  vumètre reprend les repères d'OBS (graduations tous les 6 dB, crête
  maintenue 20 s, repère de la moyenne, témoin d'entrée maintenu 1 s,
  écrêtage d'une seconde, gris en sourdine) avec des barres fines ; il suit
  la décroissance et le type de crête réglés dans le profil ; les filtres
  audio portés de chaque source (gain, noise gate, compresseur, égaliseur,
  suppression du bruit par RNNoise…) sont appliqués avant lui, comme dans
  OBS, et l'infobulle dit lesquels, et pourquoi un filtre est ignoré
  (méthode Speex, périphérique hors 48 kHz). Les entrées et
  sorties de Windows sont mesurées pour de vrai (WASAPI, sortie en boucle)
  avec le vumètre porté au bit près ; le curseur (glisser ou molette) passe
  par le fader d'OBS ; la sourdine coupe le vumètre comme dans OBS.
- **Statistiques** : processeur, mémoire, images par seconde et temps de
  construction d'une image de l'interface, espace libre du disque
  d'enregistrement, chiffres de la collection, état de chaque source audio.
- **Réglages** : vidéo, audio et sortie du profil, en lecture seule. Seule
  une liste fermée de clés est lue : les jetons de compte que `basic.ini`
  contient aussi et la clé de diffusion ne sont jamais lus ni affichés,
  pas plus que les réglages des sources (une adresse de page web peut
  contenir un jeton).
- Les commandes d'enregistrement et de diffusion sont visibles mais
  désactivées jusqu'aux sorties (phase 5).

### Chat et activité

Deux blocs de plus, détachables comme les autres, à droite dans les
dispositions OBS classique et Streamlabs :

- **Chat** : les chats de plusieurs chaînes dans un seul fil, avec l'heure,
  la plateforme et la chaîne, les badges (streamer, modérateur, VIP,
  abonné…), la couleur de chaque pseudo (éclaircie si elle est illisible
  sur le fond), les emotes en images (Twitch, 7TV, BetterTTV, FrankerFaceZ),
  les bits, et les messages effacés par la modération marqués « message
  supprimé ». Recherche par pseudo ou par texte. Barre du bas : état des
  connexions, menu **Chaînes** (suivre ou retirer une chaîne, état de
  chacune), menu **Options** (heure, plateforme, badges, emotes, taille
  du texte, vider le chat).
- **Activité** : abonnements, réabonnements, abonnements offerts, raids,
  bits et annonces, les plus récents en haut, avec le message joint.
  Recherche, menu **Filtres** par famille (avec le nombre de chacune),
  effacement. Les 500 derniers événements restent d'un lancement à l'autre.

Les deux blocs ont le fond noir et la police du chat de Twitch (Inter,
licence OFL, dans `crates/obs-app/fonts` avec sa licence) pour rester
lisibles ; leurs barres d'outils restent celles d'OBS.

Tout est lu sans compte et rien n'est envoyé aux plateformes. Ce qui manque,
dit tel quel : les follows Twitch demandent la connexion d'un compte
(EventSub) ; Kick a remplacé l'accès temps réel public que le lecteur
utilisait, donc Kick n'est pas proposé tant que la connexion n'est pas
refaite ; YouTube, TikTok, Instagram et X ne sont pas encore là. Les
chaînes et les réglages sont gardés dans `%APPDATA%\obs-rs-studio\chat.json`,
l'historique dans `activite.json`.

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

1. **Fondations de libobs** — réglages, `.ini`, collections de scènes, outil de vérification, bancs d'essai. *Fait.*
2. **Moteur de sources** — signaux et procédures, propriétés (`obs-properties.c`), registre des types de sources et cycle de vie, raccourcis clavier (`obs-hotkey.c`), modules et traductions (`obs-module.c`, `text-lookup.c`). *Fait.*
3. **Audio** — mixage par blocs de 1024 échantillons (`obs-audio.c`, `audio-io.c`), volumes, balance, pistes, faders et vumètres (`obs-audio-controls.c`), filtres audio d'`obs-filters` dont l'égaliseur et la suppression du bruit par RNNoise : *fait*. Restent la chaîne latérale du compresseur, la suppression du bruit par Speex, le rééchantillonnage (et avec lui RNNoise hors 48 kHz) et l'audio des scènes.
4. **Vidéo** — rendu des scènes sur GPU avec `wgpu` (transformations, rognage, cadres, modes de fusion, filtres de mise à l'échelle), plusieurs canevas (horizontal et vertical).
5. **Sortie** — encodeurs (matériels et x264 via FFmpeg), enregistrement, streaming RTMP/SRT/WHIP, tampon de relecture.
6. **Plugins intégrés** — captures (écran, fenêtre, jeu, webcam, audio), source navigateur, et des fonctions de diffusion prêtes à l'emploi inspirées de StreamElements (alertes, widgets, chat), recodées de zéro.
7. **Interface** — nouvelle interface, en s'appuyant sur une analyse de l'ergonomie de Streamlabs Desktop (ce qui marche, ce qui manque) pour faire mieux.

Prévu aussi : porter au bit près la branche approchée « BF96 » de dtoa pour les
rares égalités parfaites entre deux écritures d'un réel (voir
[BENCHMARKS.md](BENCHMARKS.md#remarques)).

## Licence

GPL-2.0-or-later, comme OBS Studio. Le port de RNNoise
(`crates/obs-audio/src/rnnoise`) reste sous la licence BSD de ses auteurs
(Jean-Marc Valin, Xiph.Org, Mozilla), reproduite dans
[`COPYING`](crates/obs-audio/src/rnnoise/COPYING).

# Bancs d'essai : moteur Rust contre le C d'OBS

![Facteur d'accélération par opération](docs/benchmarks.svg)

Les deux moteurs traitent **exactement les mêmes données**, et le test de parité (`crates/obs-bench/tests/parity.rs`) vérifie qu'ils produisent les mêmes octets. Côté C, ce sont les fichiers d'origine de ce dépôt (`libobs/obs-data.c`, `libobs/util/config-file.c`, `libobs/callback/*.c`, `libobs/obs-properties.c`, `libobs/obs-hotkey.c`…), non modifiés, avec jansson 2.14.1 et uthash 2.3.0 aux commits utilisés par obs-deps, et la couche pthreads de Windows d'OBS (`deps/w32-pthreads`).

| Opération | C (libobs) | Rust | Accélération |
|---|---:|---:|---:|
| Lire une collection de scènes (JSON) | 5.35 ms <sub>±1 %</sub><br><sub>85 Mo/s</sub> | 1.22 ms <sub>±1 %</sub><br><sub>373 Mo/s</sub> | **4.40×** |
| Lire un petit réglage (JSON) | 3.89 µs <sub>±3 %</sub><br><sub>43 Mo/s</sub> | 1.23 µs <sub>±2 %</sub><br><sub>137 Mo/s</sub> | **3.17×** |
| Écrire une collection (JSON indenté) | 2.54 ms <sub>±3 %</sub><br><sub>178 Mo/s</sub> | 1.18 ms <sub>±1 %</sub><br><sub>385 Mo/s</sub> | **2.16×** |
| Écrire une collection (JSON compact) | 2.17 ms <sub>±2 %</sub><br><sub>209 Mo/s</sub> | 1.00 ms <sub>±2 %</sub><br><sub>452 Mo/s</sub> | **2.16×** |
| Créer, écrire et lire 96 réglages | 14.46 µs <sub>±1 %</sub> | 9.29 µs <sub>±1 %</sub> | **1.56×** |
| Copie profonde (obs_data_apply) | 1.30 ms <sub>±2 %</sub> | 879.53 µs <sub>±2 %</sub> | **1.47×** |
| Lire basic.ini | 15.26 µs <sub>±2 %</sub><br><sub>97 Mo/s</sub> | 9.33 µs <sub>±5 %</sub><br><sub>159 Mo/s</sub> | **1.64×** |
| 12 lectures de clés .ini | 1.36 µs <sub>±2 %</sub> | 664 ns <sub>±2 %</sub> | **2.04×** |
| Analyser les 125 déclarations | 131.59 µs <sub>±2 %</sub> | 41.38 µs <sub>±3 %</sub> | **3.18×** |
| Émettre un signal (40 signaux, 4 abonnés) | 180 ns <sub>±2 %</sub> | 129 ns <sub>±1 %</sub> | **1.39×** |
| Appeler une procédure par son nom | 130 ns <sub>±3 %</sub> | 67 ns <sub>±1 %</sub> | **1.94×** |
| Paramètres du signal « volume » | 39 ns <sub>±1 %</sub> | 42 ns <sub>±1 %</sub> | **0.94×** |
| Paramètres du signal « rename » | 166 ns <sub>±2 %</sub> | 87 ns <sub>±1 %</sub> | **1.90×** |
| Créer les propriétés d'une source (30) | 13.90 µs <sub>±1 %</sub> | 8.18 µs <sub>±2 %</sub> | **1.70×** |
| 30 recherches de propriété par nom | 352 ns <sub>±2 %</sub> | 336 ns <sub>±2 %</sub> | **1.05×** |
| Appliquer des réglages (5 rappels modified) | 158 ns <sub>±2 %</sub> | 85 ns <sub>±2 %</sub> | **1.85×** |
| Passage du fil des raccourcis (200 raccourcis) | 411 ns <sub>±2 %</sub> | 124 ns <sub>±2 %</sub> | **3.30×** |
| Injecter une touche (200 raccourcis) | 148 ns <sub>±5 %</sub> | 110 ns <sub>±4 %</sub> | **1.35×** |
| Enregistrer puis retirer 100 raccourcis | 41.32 µs <sub>±1 %</sub> | 44.34 µs <sub>±1 %</sub> | **0.93×** |
| Lire les traductions de l'interface (fr-FR) | 671.22 µs <sub>±2 %</sub> | 451.29 µs <sub>±1 %</sub> | **1.49×** |
| Chercher 40 modules sur le disque | 1.89 ms <sub>±1 %</sub> | 1.14 ms <sub>±2 %</sub> | **1.67×** |
| Reconnaître un plugin (DLL, 500 exports) | 49.44 µs <sub>±3 %</sub> | 44.16 µs <sub>±3 %</sub> | **1.12×** |
| Mixer un tic audio (8 sources, 2 sorties) | 17.78 µs <sub>±1 %</sub> | 6.81 µs <sub>±2 %</sub> | **2.61×** |
| Filtre audio : noise gate (1024 échantillons, stéréo) | 8.14 µs <sub>±1 %</sub> | 3.57 µs <sub>±1 %</sub> | **2.28×** |
| Filtre audio : compresseur (1024 échantillons, stéréo) | 17.82 µs <sub>±1 %</sub> | 17.79 µs <sub>±1 %</sub> | **1.00×** |
| Filtre audio : limiteur (1024 échantillons, stéréo) | 10.66 µs <sub>±1 %</sub> | 6.40 µs <sub>±0 %</sub> | **1.66×** |
| Filtre audio : expandeur (1024 échantillons, stéréo) | 88.35 µs <sub>±0 %</sub> | 86.52 µs <sub>±1 %</sub> | **1.02×** |
| Filtre audio : compresseur ascendant (1024 échantillons, stéréo) | 75.37 µs <sub>±1 %</sub> | 74.83 µs <sub>±1 %</sub> | **1.01×** |

Temps moyen par opération, avec la demi-largeur de l'intervalle de confiance à 95 % de Criterion. Accélération = temps C ÷ temps Rust.

## Conditions

- Processeur : AMD Ryzen 7 9800X3D 8-Core Processor
- Système : windows x86_64
- Rust : rustc 1.99.1 (58cf8f9c3 2026-10-13)
- C : MSVC (`cl.exe`), optimisation `/O2` via la crate `cc` (profil `bench`)
- Mesure : Criterion 0.5, 1 s de chauffe et 4 s de mesure par cas
- Commit : `141c7e0c9` (2026-12-05)

## Données

Générées de façon déterministe par `crates/obs-bench/src/fixtures.rs` sur le modèle de vrais fichiers d'OBS (aucune donnée personnelle) :

- collection de scènes : 48 sources de 8 types (dont 16 avec 3 filtres) et 10 scènes de 14 éléments ;
- petit réglage : réglages d'encodeur ;
- `basic.ini` : profil complet (8 sections, 70 clés) ;
- signaux : toutes les déclarations écrites en dur dans le code d'OBS (libobs, plugins, interface), les 40 signaux d'une source (`obs-source.c`) avec 4 abonnés sur « volume », et 12 procédures ;
- raccourcis : 200 raccourcis de l'interface avec leurs combinaisons, une touche enfoncée ;
- modules : le fichier de langue français de l'interface d'OBS (`frontend/data/locale/fr-FR.ini`), un dossier de 40 modules avec leurs données (et 10 fichiers à ignorer), une DLL de 500 exports dont `obs_module_load` en dernier ;
- audio : 48 kHz stéréo, 8 sources qui donnent chacune 1024 échantillons par tic, mixées vers une sortie bornée et une non bornée (`audio_callback` d'`obs-audio.c` puis `input_and_output` d'`audio-io.c` côté C).

## Reproduire

```sh
cd rust
cargo test -p obs-bench --release   # parité octet pour octet avec le C
cargo bench -p obs-bench
cargo run -p obs-bench --bin bench-report
```

Les mesures dépendent de la machine et de sa charge : seul l'ordre de grandeur est comparable d'un ordinateur à l'autre.

## Remarques

- Sous Windows, libobs fait passer chaque allocation par `_aligned_malloc` (alignement de 32 octets, `libobs/util/bmem.c`), comme dans OBS. Les opérations qui allouent beaucoup, surtout `obs_data_apply`, varient donc d'une passe à l'autre côté C (de 1,1 à 1,6 ms observés pour la copie profonde, soit un facteur de 1,2× à 1,9×) ; côté Rust, la même mesure reste stable à ±1 %.
- Le moteur Rust écrit les réels comme le dtoa de jansson (forme la plus courte). Sur environ 1 valeur sur 200 000, une égalité parfaite entre deux écritures est tranchée autrement par la branche approchée « BF96 » de dtoa ; les deux textes relisent exactement le même nombre. Porter cette branche au bit près est prévu.
- Paramètres de signal : le C les range dans une pile fixe de 128 octets, sans contrôle de type ; le Rust les garde typés et en ligne (4 sans allocation). Un paramètre `ptr` y est un pointeur partagé compté (`Arc`) : la source ne peut pas disparaître pendant le rappel. Ce comptage coûte quelques nanosecondes, d'où l'égalité sur « volume ».
- Raccourcis : enregistrer un raccourci crée ses données partagées (nom, description) et un rappel compté ; le C ne copie que deux chaînes. Le Rust reste quelques pour cent derrière sur ce cas, rare en pratique (au démarrage), et devant sur ce qui tourne en continu (le fil qui lit le clavier toutes les 25 ms).
- Reconnaître un plugin : le temps est presque entièrement celui du système (ouvrir et lire le fichier) ; l'analyse elle-même prend environ 1,5 µs en Rust. Les deux côtés sont à égalité, aux variations de la machine près.

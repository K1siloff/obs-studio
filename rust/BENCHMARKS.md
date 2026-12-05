# Bancs d'essai : moteur Rust contre le C d'OBS

![Facteur d'accélération par opération](docs/benchmarks.svg)

Les deux moteurs traitent **exactement les mêmes données**, et le test de parité (`crates/obs-bench/tests/parity.rs`) vérifie qu'ils produisent les mêmes octets. Côté C, ce sont les fichiers d'origine de ce dépôt (`libobs/obs-data.c`, `libobs/util/config-file.c`, `libobs/callback/*.c`, `libobs/obs-properties.c`, `libobs/obs-hotkey.c`…), non modifiés, avec jansson 2.14.1 et uthash 2.3.0 aux commits utilisés par obs-deps, et la couche pthreads de Windows d'OBS (`deps/w32-pthreads`).

| Opération | C (libobs) | Rust | Accélération |
|---|---:|---:|---:|
| Lire une collection de scènes (JSON) | 5.72 ms <sub>±2 %</sub><br><sub>79 Mo/s</sub> | 1.29 ms <sub>±1 %</sub><br><sub>351 Mo/s</sub> | **4.43×** |
| Lire un petit réglage (JSON) | 3.81 µs <sub>±1 %</sub><br><sub>44 Mo/s</sub> | 1.14 µs <sub>±2 %</sub><br><sub>147 Mo/s</sub> | **3.33×** |
| Écrire une collection (JSON indenté) | 2.27 ms <sub>±2 %</sub><br><sub>200 Mo/s</sub> | 1.16 ms <sub>±1 %</sub><br><sub>390 Mo/s</sub> | **1.95×** |
| Écrire une collection (JSON compact) | 2.13 ms <sub>±1 %</sub><br><sub>213 Mo/s</sub> | 1.05 ms <sub>±2 %</sub><br><sub>432 Mo/s</sub> | **2.03×** |
| Créer, écrire et lire 96 réglages | 14.90 µs <sub>±2 %</sub> | 10.13 µs <sub>±2 %</sub> | **1.47×** |
| Copie profonde (obs_data_apply) | 1.45 ms <sub>±1 %</sub> | 866.60 µs <sub>±1 %</sub> | **1.68×** |
| Lire basic.ini | 15.44 µs <sub>±2 %</sub><br><sub>96 Mo/s</sub> | 8.65 µs <sub>±2 %</sub><br><sub>172 Mo/s</sub> | **1.78×** |
| 12 lectures de clés .ini | 1.26 µs <sub>±2 %</sub> | 615 ns <sub>±3 %</sub> | **2.04×** |
| Analyser les 125 déclarations | 129.18 µs <sub>±2 %</sub> | 42.36 µs <sub>±2 %</sub> | **3.05×** |
| Émettre un signal (40 signaux, 4 abonnés) | 157 ns <sub>±1 %</sub> | 124 ns <sub>±1 %</sub> | **1.27×** |
| Appeler une procédure par son nom | 124 ns <sub>±2 %</sub> | 64 ns <sub>±1 %</sub> | **1.94×** |
| Paramètres du signal « volume » | 43 ns <sub>±2 %</sub> | 41 ns <sub>±1 %</sub> | **1.05×** |
| Paramètres du signal « rename » | 157 ns <sub>±2 %</sub> | 84 ns <sub>±1 %</sub> | **1.88×** |
| Créer les propriétés d'une source (30) | 14.02 µs <sub>±1 %</sub> | 8.11 µs <sub>±1 %</sub> | **1.73×** |
| 30 recherches de propriété par nom | 365 ns <sub>±1 %</sub> | 324 ns <sub>±2 %</sub> | **1.13×** |
| Appliquer des réglages (5 rappels modified) | 152 ns <sub>±1 %</sub> | 85 ns <sub>±1 %</sub> | **1.78×** |
| Passage du fil des raccourcis (200 raccourcis) | 379 ns <sub>±1 %</sub> | 118 ns <sub>±2 %</sub> | **3.22×** |
| Injecter une touche (200 raccourcis) | 118 ns <sub>±2 %</sub> | 112 ns <sub>±2 %</sub> | **1.05×** |
| Enregistrer puis retirer 100 raccourcis | 41.50 µs <sub>±1 %</sub> | 42.81 µs <sub>±1 %</sub> | **0.97×** |
| Lire les traductions de l'interface (fr-FR) | 594.75 µs <sub>±1 %</sub> | 376.53 µs <sub>±2 %</sub> | **1.58×** |
| Chercher 40 modules sur le disque | 1.49 ms <sub>±1 %</sub> | 935.24 µs <sub>±1 %</sub> | **1.59×** |
| Reconnaître un plugin (DLL, 500 exports) | 34.71 µs <sub>±2 %</sub> | 31.49 µs <sub>±2 %</sub> | **1.10×** |
| Mixer un tic audio (8 sources, 2 sorties) | 15.89 µs <sub>±1 %</sub> | 5.75 µs <sub>±1 %</sub> | **2.76×** |
| Filtre audio : noise gate (1024 échantillons, stéréo) | 8.37 µs <sub>±2 %</sub> | 3.87 µs <sub>±2 %</sub> | **2.16×** |
| Filtre audio : compresseur (1024 échantillons, stéréo) | 17.62 µs <sub>±2 %</sub> | 17.03 µs <sub>±1 %</sub> | **1.03×** |
| Filtre audio : limiteur (1024 échantillons, stéréo) | 10.56 µs <sub>±2 %</sub> | 6.30 µs <sub>±0 %</sub> | **1.68×** |
| Filtre audio : expandeur (1024 échantillons, stéréo) | 86.40 µs <sub>±1 %</sub> | 83.90 µs <sub>±1 %</sub> | **1.03×** |
| Filtre audio : compresseur ascendant (1024 échantillons, stéréo) | 73.93 µs <sub>±1 %</sub> | 74.69 µs <sub>±2 %</sub> | **0.99×** |
| Filtre audio : égaliseur trois bandes (1024 échantillons, stéréo) | 9.16 µs <sub>±1 %</sub> | 9.06 µs <sub>±2 %</sub> | **1.01×** |
| Filtre audio : suppression du bruit RNNoise (1024 échantillons, stéréo) | 514.68 µs <sub>±1 %</sub> | 501.02 µs <sub>±1 %</sub> | **1.03×** |

Temps moyen par opération, avec la demi-largeur de l'intervalle de confiance à 95 % de Criterion. Accélération = temps C ÷ temps Rust.

## Conditions

- Processeur : AMD Ryzen 7 9800X3D 8-Core Processor
- Système : windows x86_64
- Rust : rustc 1.99.1 (58cf8f9c3 2026-10-13)
- C : MSVC (`cl.exe`), optimisation `/O2` via la crate `cc` (profil `bench`)
- Mesure : Criterion 0.5, 1 s de chauffe et 4 s de mesure par cas
- Commit : `398908ac8` (2026-12-05)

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

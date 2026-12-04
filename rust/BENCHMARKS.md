# Bancs d'essai : moteur Rust contre le C d'OBS

![Facteur d'accélération par opération](docs/benchmarks.svg)

Les deux moteurs traitent **exactement les mêmes données**, et le test de parité (`crates/obs-bench/tests/parity.rs`) vérifie qu'ils produisent les mêmes octets. Côté C, ce sont les fichiers d'origine de ce dépôt (`libobs/obs-data.c`, `libobs/util/config-file.c`, `libobs/callback/*.c`, `libobs/obs-properties.c`, `libobs/obs-hotkey.c`…), non modifiés, avec jansson 2.14.1 et uthash 2.3.0 aux commits utilisés par obs-deps, et la couche pthreads de Windows d'OBS (`deps/w32-pthreads`).

| Opération | C (libobs) | Rust | Accélération |
|---|---:|---:|---:|
| Lire une collection de scènes (JSON) | 7.50 ms <sub>±4 %</sub><br><sub>61 Mo/s</sub> | 1.52 ms <sub>±3 %</sub><br><sub>299 Mo/s</sub> | **4.94×** |
| Lire un petit réglage (JSON) | 4.07 µs <sub>±2 %</sub><br><sub>41 Mo/s</sub> | 1.30 µs <sub>±2 %</sub><br><sub>129 Mo/s</sub> | **3.14×** |
| Écrire une collection (JSON indenté) | 2.55 ms <sub>±1 %</sub><br><sub>178 Mo/s</sub> | 1.33 ms <sub>±2 %</sub><br><sub>341 Mo/s</sub> | **1.91×** |
| Écrire une collection (JSON compact) | 2.51 ms <sub>±2 %</sub><br><sub>181 Mo/s</sub> | 1.32 ms <sub>±2 %</sub><br><sub>344 Mo/s</sub> | **1.90×** |
| Créer, écrire et lire 96 réglages | 16.83 µs <sub>±2 %</sub> | 11.71 µs <sub>±1 %</sub> | **1.44×** |
| Copie profonde (obs_data_apply) | 1.30 ms <sub>±2 %</sub> | 938.05 µs <sub>±1 %</sub> | **1.39×** |
| Lire basic.ini | 19.63 µs <sub>±5 %</sub><br><sub>76 Mo/s</sub> | 9.38 µs <sub>±2 %</sub><br><sub>158 Mo/s</sub> | **2.09×** |
| 12 lectures de clés .ini | 1.47 µs <sub>±3 %</sub> | 755 ns <sub>±3 %</sub> | **1.94×** |
| Analyser les 125 déclarations | 146.32 µs <sub>±2 %</sub> | 48.62 µs <sub>±2 %</sub> | **3.01×** |
| Émettre un signal (40 signaux, 4 abonnés) | 187 ns <sub>±2 %</sub> | 148 ns <sub>±1 %</sub> | **1.27×** |
| Appeler une procédure par son nom | 148 ns <sub>±3 %</sub> | 87 ns <sub>±2 %</sub> | **1.70×** |
| Paramètres du signal « volume » | 46 ns <sub>±2 %</sub> | 45 ns <sub>±1 %</sub> | **1.04×** |
| Paramètres du signal « rename » | 184 ns <sub>±3 %</sub> | 95 ns <sub>±1 %</sub> | **1.94×** |
| Créer les propriétés d'une source (30) | 16.16 µs <sub>±1 %</sub> | 9.31 µs <sub>±2 %</sub> | **1.74×** |
| 30 recherches de propriété par nom | 418 ns <sub>±2 %</sub> | 350 ns <sub>±2 %</sub> | **1.19×** |
| Appliquer des réglages (5 rappels modified) | 181 ns <sub>±2 %</sub> | 94 ns <sub>±1 %</sub> | **1.94×** |
| Passage du fil des raccourcis (200 raccourcis) | 559 ns <sub>±4 %</sub> | 138 ns <sub>±1 %</sub> | **4.05×** |
| Injecter une touche (200 raccourcis) | 142 ns <sub>±2 %</sub> | 108 ns <sub>±3 %</sub> | **1.31×** |
| Enregistrer puis retirer 100 raccourcis | 45.85 µs <sub>±2 %</sub> | 48.35 µs <sub>±2 %</sub> | **0.95×** |
| Lire les traductions de l'interface (fr-FR) | 695.36 µs <sub>±1 %</sub> | 436.03 µs <sub>±2 %</sub> | **1.59×** |
| Chercher 40 modules sur le disque | 1.71 ms <sub>±1 %</sub> | 1.09 ms <sub>±2 %</sub> | **1.57×** |
| Reconnaître un plugin (DLL, 500 exports) | 41.05 µs <sub>±2 %</sub> | 42.73 µs <sub>±2 %</sub> | **0.96×** |

Temps moyen par opération, avec la demi-largeur de l'intervalle de confiance à 95 % de Criterion. Accélération = temps C ÷ temps Rust.

## Conditions

- Processeur : AMD Ryzen 7 9800X3D 8-Core Processor
- Système : windows x86_64
- Rust : rustc 1.99.1 (58cf8f9c3 2026-10-13)
- C : MSVC (`cl.exe`), optimisation `/O2` via la crate `cc` (profil `bench`)
- Mesure : Criterion 0.5, 1 s de chauffe et 4 s de mesure par cas
- Commit : `9c44bae9c` (2026-12-04)

## Données

Générées de façon déterministe par `crates/obs-bench/src/fixtures.rs` sur le modèle de vrais fichiers d'OBS (aucune donnée personnelle) :

- collection de scènes : 48 sources de 8 types (dont 16 avec 3 filtres) et 10 scènes de 14 éléments ;
- petit réglage : réglages d'encodeur ;
- `basic.ini` : profil complet (8 sections, 70 clés) ;
- signaux : toutes les déclarations écrites en dur dans le code d'OBS (libobs, plugins, interface), les 40 signaux d'une source (`obs-source.c`) avec 4 abonnés sur « volume », et 12 procédures ;
- raccourcis : 200 raccourcis de l'interface avec leurs combinaisons, une touche enfoncée ;
- modules : le fichier de langue français de l'interface d'OBS (`frontend/data/locale/fr-FR.ini`), un dossier de 40 modules avec leurs données (et 10 fichiers à ignorer), une DLL de 500 exports dont `obs_module_load` en dernier.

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

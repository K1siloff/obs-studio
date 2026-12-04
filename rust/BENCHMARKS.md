# Bancs d'essai : moteur Rust contre le C d'OBS

![Facteur d'accélération par opération](docs/benchmarks.svg)

Les deux moteurs traitent **exactement les mêmes données**, et le test de parité (`crates/obs-bench/tests/parity.rs`) vérifie qu'ils produisent les mêmes octets. Côté C, ce sont les fichiers d'origine de ce dépôt (`libobs/obs-data.c`, `libobs/util/config-file.c`, `libobs/callback/*.c`, `libobs/obs-properties.c`…), non modifiés, avec jansson 2.14.1 et uthash 2.3.0 aux commits utilisés par obs-deps, et la couche pthreads de Windows d'OBS (`deps/w32-pthreads`).

| Opération | C (libobs) | Rust | Accélération |
|---|---:|---:|---:|
| Lire une collection de scènes (JSON) | 6.64 ms <sub>±3 %</sub><br><sub>68 Mo/s</sub> | 1.41 ms <sub>±1 %</sub><br><sub>322 Mo/s</sub> | **4.71×** |
| Lire un petit réglage (JSON) | 3.83 µs <sub>±2 %</sub><br><sub>44 Mo/s</sub> | 1.24 µs <sub>±1 %</sub><br><sub>136 Mo/s</sub> | **3.10×** |
| Écrire une collection (JSON indenté) | 2.31 ms <sub>±1 %</sub><br><sub>196 Mo/s</sub> | 1.23 ms <sub>±2 %</sub><br><sub>368 Mo/s</sub> | **1.88×** |
| Écrire une collection (JSON compact) | 2.20 ms <sub>±1 %</sub><br><sub>206 Mo/s</sub> | 1.15 ms <sub>±2 %</sub><br><sub>394 Mo/s</sub> | **1.91×** |
| Créer, écrire et lire 96 réglages | 14.89 µs <sub>±2 %</sub> | 10.33 µs <sub>±1 %</sub> | **1.44×** |
| Copie profonde (obs_data_apply) | 1.14 ms <sub>±1 %</sub> | 917.21 µs <sub>±1 %</sub> | **1.24×** |
| Lire basic.ini | 16.79 µs <sub>±1 %</sub><br><sub>88 Mo/s</sub> | 9.73 µs <sub>±1 %</sub><br><sub>153 Mo/s</sub> | **1.73×** |
| 12 lectures de clés .ini | 1.47 µs <sub>±1 %</sub> | 654 ns <sub>±1 %</sub> | **2.25×** |
| Analyser les 125 déclarations | 131.77 µs <sub>±2 %</sub> | 43.91 µs <sub>±2 %</sub> | **3.00×** |
| Émettre un signal (40 signaux, 4 abonnés) | 175 ns <sub>±2 %</sub> | 131 ns <sub>±1 %</sub> | **1.34×** |
| Appeler une procédure par son nom | 129 ns <sub>±2 %</sub> | 68 ns <sub>±1 %</sub> | **1.91×** |
| Paramètres du signal « volume » | 46 ns <sub>±2 %</sub> | 42 ns <sub>±1 %</sub> | **1.10×** |
| Paramètres du signal « rename » | 157 ns <sub>±2 %</sub> | 88 ns <sub>±1 %</sub> | **1.80×** |
| Créer les propriétés d'une source (30) | 15.71 µs <sub>±2 %</sub> | 8.96 µs <sub>±1 %</sub> | **1.75×** |
| 30 recherches de propriété par nom | 412 ns <sub>±3 %</sub> | 334 ns <sub>±2 %</sub> | **1.23×** |
| Appliquer des réglages (5 rappels modified) | 160 ns <sub>±1 %</sub> | 87 ns <sub>±1 %</sub> | **1.84×** |

Temps moyen par opération, avec la demi-largeur de l'intervalle de confiance à 95 % de Criterion. Accélération = temps C ÷ temps Rust.

## Conditions

- Processeur : AMD Ryzen 7 9800X3D 8-Core Processor
- Système : windows x86_64
- Rust : rustc 1.99.1 (58cf8f9c3 2026-10-13)
- C : MSVC (`cl.exe`), optimisation `/O2` via la crate `cc` (profil `bench`)
- Mesure : Criterion 0.5, 1 s de chauffe et 4 s de mesure par cas
- Commit : `6505f95c9` (2026-12-04)

## Données

Générées de façon déterministe par `crates/obs-bench/src/fixtures.rs` sur le modèle de vrais fichiers d'OBS (aucune donnée personnelle) :

- collection de scènes : 48 sources de 8 types (dont 16 avec 3 filtres) et 10 scènes de 14 éléments ;
- petit réglage : réglages d'encodeur ;
- `basic.ini` : profil complet (8 sections, 70 clés) ;
- signaux : toutes les déclarations écrites en dur dans le code d'OBS (libobs, plugins, interface), les 40 signaux d'une source (`obs-source.c`) avec 4 abonnés sur « volume », et 12 procédures.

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

# Bancs d'essai : moteur Rust contre le C d'OBS

![Facteur d'accélération par opération](docs/benchmarks.svg)

Les deux moteurs traitent **exactement les mêmes données**, et le test de parité (`crates/obs-bench/tests/parity.rs`) vérifie qu'ils produisent les mêmes octets. Côté C, ce sont les fichiers d'origine de ce dépôt (`libobs/obs-data.c`, `libobs/util/config-file.c`…), non modifiés, avec jansson 2.14.1 et uthash 2.3.0 aux commits utilisés par obs-deps, et la couche pthreads de Windows d'OBS (`deps/w32-pthreads`).

| Opération | C (libobs) | Rust | Accélération |
|---|---:|---:|---:|
| Lire une collection de scènes (JSON) | 6.56 ms <sub>±4 %</sub><br><sub>69 Mo/s</sub> | 1.35 ms <sub>±1 %</sub><br><sub>337 Mo/s</sub> | **4.87×** |
| Lire un petit réglage (JSON) | 3.83 µs <sub>±2 %</sub><br><sub>44 Mo/s</sub> | 1.18 µs <sub>±1 %</sub><br><sub>143 Mo/s</sub> | **3.25×** |
| Écrire une collection (JSON indenté) | 2.30 ms <sub>±1 %</sub><br><sub>198 Mo/s</sub> | 1.22 ms <sub>±1 %</sub><br><sub>371 Mo/s</sub> | **1.88×** |
| Écrire une collection (JSON compact) | 2.11 ms <sub>±1 %</sub><br><sub>215 Mo/s</sub> | 1.07 ms <sub>±1 %</sub><br><sub>425 Mo/s</sub> | **1.98×** |
| Créer, écrire et lire 96 réglages | 15.22 µs <sub>±2 %</sub> | 10.19 µs <sub>±1 %</sub> | **1.49×** |
| Copie profonde (obs_data_apply) | 1.59 ms <sub>±1 %</sub> | 900.58 µs <sub>±1 %</sub> | **1.76×** |
| Lire basic.ini | 15.81 µs <sub>±1 %</sub><br><sub>94 Mo/s</sub> | 8.79 µs <sub>±1 %</sub><br><sub>169 Mo/s</sub> | **1.80×** |
| 12 lectures de clés .ini | 1.30 µs <sub>±1 %</sub> | 621 ns <sub>±1 %</sub> | **2.10×** |

Temps moyen par opération, avec la demi-largeur de l'intervalle de confiance à 95 % de Criterion. Accélération = temps C ÷ temps Rust.

## Conditions

- Processeur : AMD Ryzen 7 9800X3D 8-Core Processor
- Système : windows x86_64
- Rust : rustc 1.99.1 (58cf8f9c3 2026-10-13)
- C : MSVC (`cl.exe`), optimisation `/O2` via la crate `cc` (profil `bench`)
- Mesure : Criterion 0.5, 1 s de chauffe et 4 s de mesure par cas
- Commit : `5a2855553` (2026-12-04)

## Données

Générées de façon déterministe par `crates/obs-bench/src/fixtures.rs` sur le modèle de vrais fichiers d'OBS (aucune donnée personnelle) :

- collection de scènes : 48 sources de 8 types (dont 16 avec 3 filtres) et 10 scènes de 14 éléments ;
- petit réglage : réglages d'encodeur ;
- `basic.ini` : profil complet (8 sections, 70 clés).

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

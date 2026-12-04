//! Banc d'essai : le moteur Rust face au code C d'OBS.
//!
//! - [`c`] : appels directs aux fonctions de libobs compilées depuis ce dépôt
//!   (`obs-data.c`, `config-file.c`) et jansson 2.14.1, comme dans OBS.
//! - [`fixtures`] : données de test générées de façon déterministe (aucune
//!   donnée personnelle), identiques pour les deux moteurs.

pub mod c;
pub mod fixtures;
pub mod props_fixture;

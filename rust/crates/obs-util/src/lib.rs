//! Utilitaires de base, portés de `libobs/util`.
//!
//! - [`cfmt`] : formatage et lecture des nombres exactement comme le C
//!   (`%.17g`, `%g`, `strtoll`, `strtod`), pour écrire des fichiers identiques
//!   à ceux d'OBS.
//! - [`fs`] : lecture UTF-8 sans BOM et écriture « sûre » (fichier temporaire,
//!   puis remplacement avec sauvegarde), comme `os_quick_write_utf8_file_safe`.
//! - [`math`] : petits vecteurs utilisés par les réglages (`vec2`, `vec3`…).

pub mod cfmt;
pub mod fs;
pub mod math;
pub mod text_lookup;

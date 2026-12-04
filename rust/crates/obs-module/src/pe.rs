//! `get_plugin_info` (`util/platform-windows.c`) : un fichier est un plugin
//! OBS s'il exporte `obs_module_load`.
//!
//! Le C projette le fichier en mémoire et suit les en-têtes PE sans vérifier
//! les bornes ; une lecture hors de la projection déclenche une exception
//! qu'il traite comme « c'est un plugin ». Ici un fichier de 4 Mio au plus
//! est lu d'une seule lecture ; un plus gros par blocs de 64 Kio, seulement
//! ceux dont on a besoin (comme la projection, qui ne charge que les pages
//! touchées). Chaque lecture est vérifiée : une lecture
//! dans la dernière page (complétée de zéros par la projection) vaut zéro,
//! une lecture au-delà donne la même réponse que l'exception du C.
//!
//! Comme le C (compilé en 64 bits), les en-têtes sont toujours lus au format
//! PE32+.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs::File;
use std::io::{Seek, SeekFrom};

const PAGE: usize = 4096;

/// Lecture hors de la projection : le C reçoit une exception.
struct Fault;

/// Taille des blocs lus dans un gros fichier.
const CHUNK: usize = 64 * 1024;
/// Jusqu'à cette taille, le fichier est lu d'une seule lecture.
const WHOLE_FILE: usize = 4 * 1024 * 1024;

/// Blocs déjà lus d'un gros fichier, par numéro.
type Chunks = HashMap<usize, Box<[u8]>>;

enum Backing<'a> {
    Bytes(&'a [u8]),
    /// Fichier, sa taille, blocs déjà lus.
    File(RefCell<(File, usize, Chunks)>),
}

struct View<'a> {
    backing: Backing<'a>,
    /// Taille projetée : la taille du fichier arrondie à la page.
    mapped: usize,
}

#[cfg(windows)]
fn read_at(file: &File, buf: &mut [u8], at: u64) -> std::io::Result<usize> {
    std::os::windows::fs::FileExt::seek_read(file, buf, at)
}

#[cfg(unix)]
fn read_at(file: &File, buf: &mut [u8], at: u64) -> std::io::Result<usize> {
    std::os::unix::fs::FileExt::read_at(file, buf, at)
}

/// Un bloc, complété de zéros après la fin du fichier (`len` octets) : une
/// seule lecture quand le système rend tout d'un coup.
fn read_chunk(file: &File, len: usize, index: usize) -> Result<Box<[u8]>, Fault> {
    let mut chunk = vec![0u8; CHUNK].into_boxed_slice();
    let start = (index * CHUNK) as u64;
    let want = len.saturating_sub(index * CHUNK).min(CHUNK);
    let mut filled = 0;
    while filled < want {
        match read_at(file, &mut chunk[filled..want], start + filled as u64) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            // Erreur d'entrée-sortie dans une page projetée : exception.
            Err(_) => return Err(Fault),
        }
    }
    Ok(chunk)
}

impl View<'_> {
    fn byte(&self, at: usize) -> Result<u8, Fault> {
        if at >= self.mapped {
            return Err(Fault);
        }
        match &self.backing {
            Backing::Bytes(b) => Ok(b.get(at).copied().unwrap_or(0)),
            Backing::File(cell) => {
                let mut guard = cell.borrow_mut();
                let (file, len, chunks) = &mut *guard;
                let index = at / CHUNK;
                if let Some(c) = chunks.get(&index) {
                    return Ok(c[at % CHUNK]);
                }
                let chunk = read_chunk(file, *len, index)?;
                let b = chunk[at % CHUNK];
                chunks.insert(index, chunk);
                Ok(b)
            }
        }
    }

    fn u16(&self, at: usize) -> Result<u16, Fault> {
        Ok(u16::from_le_bytes([self.byte(at)?, self.byte(at.checked_add(1).ok_or(Fault)?)?]))
    }

    fn u32(&self, at: usize) -> Result<u32, Fault> {
        if let Backing::Bytes(b) = &self.backing
            && let Some(w) = at.checked_add(4).and_then(|end| b.get(at..end))
        {
            return Ok(u32::from_le_bytes([w[0], w[1], w[2], w[3]]));
        }
        let mut b = [0u8; 4];
        for (i, v) in b.iter_mut().enumerate() {
            *v = self.byte(at.checked_add(i).ok_or(Fault)?)?;
        }
        Ok(u32::from_le_bytes(b))
    }

    /// Adresse `base + a - b + c` du C, en arithmétique de pointeurs.
    fn offset(a: u32, b: u32, c: u32) -> Result<usize, Fault> {
        let v = i64::from(a) - i64::from(b) + i64::from(c);
        usize::try_from(v).map_err(|_| Fault)
    }

    /// `strcmp(name, "obs_module_load") == 0`
    fn is_name(&self, at: usize, expected: &[u8]) -> Result<bool, Fault> {
        // Tout le nom est dans le fichier : aucune lecture ne peut fauter.
        if let Backing::Bytes(b) = &self.backing
            && let Some(w) = at.checked_add(expected.len() + 1).and_then(|end| b.get(at..end))
        {
            return Ok(&w[..expected.len()] == expected && w[expected.len()] == 0);
        }
        for (i, e) in expected.iter().chain(std::iter::once(&0)).enumerate() {
            if self.byte(at.checked_add(i).ok_or(Fault)?)? != *e {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

const SECTION_SIZE: usize = 40;

/// `has_obs_export` (une erreur est l'exception que le C intercepte).
fn has_obs_export(v: &View<'_>, nt: usize) -> Result<bool, Fault> {
    // OptionalHeader64.DataDirectory[IMAGE_DIRECTORY_ENTRY_EXPORT]
    let dd = nt + 24 + 112;
    let (dd_va, dd_size) = (v.u32(dd)?, v.u32(dd + 4)?);
    if dd_size == 0 {
        return Ok(false);
    }
    let sections = v.u16(nt + 6)?;
    let first = nt + 24 + usize::from(v.u16(nt + 20)?);
    let va = |s: usize| v.u32(s + 12);
    let raw = |s: usize| v.u32(s + 20);

    let mut section = first;
    let mut last = first;
    for _ in 0..sections {
        if va(section)? <= dd_va {
            last = section;
            section += SECTION_SIZE;
        } else {
            break;
        }
    }
    // Le C relit l'en-tête qui suit la dernière section (souvent des zéros).
    if va(last)? > dd_va || va(section)? <= dd_va {
        return Ok(false);
    }
    let (s_va, s_raw) = (va(last)?, raw(last)?);
    let export = View::offset(dd_va, s_va, s_raw)?;
    let names = v.u32(export + 24)?;
    if names == 0 {
        return Ok(false);
    }
    let names_ptr = View::offset(v.u32(export + 32)?, s_va, s_raw)?;
    for j in 0..names as usize {
        let name = View::offset(v.u32(names_ptr + j * 4)?, s_va, s_raw)?;
        if v.is_name(name, b"obs_module_load")? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn check(v: &View<'_>) -> Result<bool, Fault> {
    if v.mapped == 0 {
        // CreateFileMapping refuse un fichier vide.
        return Ok(false);
    }
    if v.u16(0)? != 0x5A4D {
        return Ok(false);
    }
    let lfanew = v.u32(0x3C)? as i32;
    let nt = usize::try_from(lfanew).map_err(|_| Fault)?;
    if v.u32(nt)? != 0x0000_4550 {
        return Ok(false);
    }
    has_obs_export(v, nt)
}

fn bytes_view(bytes: &[u8]) -> View<'_> {
    View { backing: Backing::Bytes(bytes), mapped: bytes.len().div_ceil(PAGE) * PAGE }
}

/// `get_plugin_info` sur le contenu d'un fichier.
pub fn is_obs_plugin_bytes(bytes: &[u8]) -> bool {
    // Les deux `__except` du C répondent « c'est un plugin ».
    check(&bytes_view(bytes)).unwrap_or(true)
}

/// Le C lirait hors de la projection du fichier : sa réponse dépend alors
/// de ce qui suit en mémoire (exception ou non). Sert aux tests de parité.
#[doc(hidden)]
pub fn reads_outside_mapping(bytes: &[u8]) -> bool {
    check(&bytes_view(bytes)).is_err()
}

/// `get_plugin_info` : le chemin reçoit `.dll` s'il n'en contient pas.
pub fn is_obs_plugin(path: &str) -> bool {
    let mut p = path.replace('\\', "/");
    if !p.contains(".dll") {
        p.push_str(".dll");
    }
    let Ok(file) = File::open(&p) else { return false };
    // La taille par un déplacement en fin de fichier : moins coûteux que les
    // métadonnées sous Windows (les lectures suivantes donnent leur position).
    let Ok(len) = (&file).seek(SeekFrom::End(0)) else { return false };
    let Ok(len) = usize::try_from(len) else { return false };
    if len <= WHOLE_FILE {
        let mut bytes = vec![0u8; len];
        let mut filled = 0;
        while filled < len {
            match read_at(&file, &mut bytes[filled..], filled as u64) {
                Ok(0) => break,
                Ok(n) => filled += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                // Erreur d'entrée-sortie dans la projection : exception.
                Err(_) => return true,
            }
        }
        return is_obs_plugin_bytes(&bytes);
    }
    let v =
        View { backing: Backing::File(RefCell::new((file, len, HashMap::new()))), mapped: len.div_ceil(PAGE) * PAGE };
    check(&v).unwrap_or(true)
}

//! Lecture et écriture de fichiers texte, comme `util/platform.c`.

use std::io::{self, Write};
use std::path::{Path, PathBuf};

const BOM: &[u8] = b"\xEF\xBB\xBF";

/// `os_quick_read_utf8_file` : lit tout le fichier en retirant un BOM UTF-8 éventuel.
pub fn read_utf8(path: impl AsRef<Path>) -> io::Result<String> {
    let bytes = std::fs::read(path)?;
    let bytes = bytes.strip_prefix(BOM).unwrap_or(&bytes);
    String::from_utf8(bytes.to_vec()).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// `os_quick_write_utf8_file` : écrit le texte, précédé d'un BOM si `bom` est vrai.
pub fn write_utf8(path: impl AsRef<Path>, text: &str, bom: bool) -> io::Result<()> {
    let mut f = std::fs::File::create(path)?;
    if bom {
        f.write_all(BOM)?;
    }
    f.write_all(text.as_bytes())?;
    f.flush()
}

/// Ajoute une extension comme le fait libobs : `fichier` + `.` + `ext`
/// (le point n'est pas doublé si `ext` le contient déjà).
pub fn with_extra_ext(path: &Path, ext: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    if !ext.starts_with('.') {
        s.push(".");
    }
    s.push(ext);
    PathBuf::from(s)
}

/// `os_safe_replace` : remplace `target` par `from`, en gardant l'ancien
/// `target` dans `backup` si demandé. Si `target` n'existe pas, c'est un
/// simple renommage.
pub fn safe_replace(target: &Path, from: &Path, backup: Option<&Path>) -> io::Result<()> {
    if let Some(backup) = backup
        && target.exists()
    {
        if backup.exists() {
            std::fs::remove_file(backup)?;
        }
        std::fs::rename(target, backup)?;
    }
    std::fs::rename(from, target)
}

/// `os_quick_write_utf8_file_safe` : écrit d'abord `path.temp_ext`, puis
/// remplace `path` en conservant l'ancienne version dans `path.backup_ext`.
pub fn write_utf8_safe(
    path: impl AsRef<Path>,
    text: &str,
    bom: bool,
    temp_ext: &str,
    backup_ext: Option<&str>,
) -> io::Result<()> {
    let path = path.as_ref();
    if temp_ext.is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "extension temporaire vide"));
    }
    let temp = with_extra_ext(path, temp_ext);
    write_utf8(&temp, text, bom)?;
    let backup = backup_ext.filter(|e| !e.is_empty()).map(|e| with_extra_ext(path, e));
    safe_replace(path, &temp, backup.as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ecriture_sure_avec_sauvegarde() {
        let dir = std::env::temp_dir().join(format!("obs-util-fs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.json");

        write_utf8_safe(&file, "v1", false, "tmp", Some("bak")).unwrap();
        assert_eq!(read_utf8(&file).unwrap(), "v1");
        write_utf8_safe(&file, "v2", true, ".tmp", Some("bak")).unwrap();
        assert_eq!(read_utf8(&file).unwrap(), "v2");
        assert_eq!(read_utf8(dir.join("a.json.bak")).unwrap(), "v1");
        assert!(!dir.join("a.json.tmp").exists());
        assert_eq!(&std::fs::read(&file).unwrap()[..3], BOM);

        std::fs::remove_dir_all(&dir).unwrap();
    }
}

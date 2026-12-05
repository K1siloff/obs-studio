//! Noms des enregistrements : `os_generate_formatted_filename` (libobs),
//! `GetFormatString`, `GetFormatExt`, `FindBestFilename` et
//! `GetOutputFilename` (`OBSApp.cpp`), `SetupAutoRemux`.

use chrono::{DateTime, Local};
use std::path::Path;

/// Ce que les noms peuvent citer de la vidéo (`obs_get_video_info`).
#[derive(Clone, Debug)]
pub struct NameInfo {
    pub fps: (u32, u32),
    pub base: (u32, u32),
    pub output: (u32, u32),
    /// `get_video_format_name` (« NV12 », « I420 »…).
    pub format: String,
}

/// `os_generate_formatted_filename` : codes de date (`%CCYY`, `%hh`…,
/// puis ceux de `strftime`), `%FPS`, `%CRES`, `%ORES`, `%VF`, `%s` ; un
/// `%` inconnu disparaît. `tz` est le nom du fuseau (`%Z`).
pub fn generate(ext: &str, space: bool, format: &str, now: &DateTime<Local>, tz: &str, info: &NameInfo) -> String {
    const SPEC: [(&str, &str); 23] = [
        ("%CCYY", "%Y"),
        ("%YY", "%y"),
        ("%MM", "%m"),
        ("%DD", "%d"),
        ("%hh", "%H"),
        ("%mm", "%M"),
        ("%ss", "%S"),
        ("%%", "%%"),
        ("%a", ""),
        ("%A", ""),
        ("%b", ""),
        ("%B", ""),
        ("%d", ""),
        ("%H", ""),
        ("%I", ""),
        ("%m", ""),
        ("%M", ""),
        ("%p", ""),
        ("%S", ""),
        ("%y", ""),
        ("%Y", ""),
        ("%z", ""),
        ("%Z", ""),
    ];
    // `strftime` dans la locale « C ».
    let strftime = |code: &str| -> String {
        match code {
            "%%" => "%".to_owned(),
            "%Z" => tz.to_owned(),
            c => now.format(c).to_string(),
        }
    };
    let mut sf: Vec<u8> = format.as_bytes().to_vec();
    let mut pos = 0;
    while pos < sf.len() {
        let mut convert = String::new();
        for (from, to) in SPEC {
            if !convert.is_empty() {
                break;
            }
            if sf[pos..].starts_with(from.as_bytes()) {
                convert = strftime(if to.is_empty() { from } else { to });
                // `valid_string` : autre chose que des espaces.
                if !convert.is_empty() && convert.bytes().any(|b| b != b' ') {
                    sf.splice(pos..pos + from.len(), convert.bytes());
                }
            }
        }
        if convert.is_empty() {
            let rest = &sf[pos..];
            let special = if rest.starts_with(b"%FPS") {
                let (num, den) = info.fps;
                Some((4, if den <= 1 { num.to_string() } else { format!("{:.2}", f64::from(num) / f64::from(den)) }))
            } else if rest.starts_with(b"%CRES") {
                Some((5, format!("{}x{}", info.base.0, info.base.1)))
            } else if rest.starts_with(b"%ORES") {
                Some((5, format!("{}x{}", info.output.0, info.output.1)))
            } else if rest.starts_with(b"%VF") {
                Some((3, info.format.clone()))
            } else if rest.starts_with(b"%s") {
                Some((2, now.timestamp().to_string()))
            } else {
                None
            };
            if let Some((len, text)) = special {
                sf.splice(pos..pos + len, text.bytes());
                convert = text;
            }
        }
        if !convert.is_empty() {
            pos += convert.len();
        } else if sf[pos] == b'%' {
            sf.remove(pos);
        } else {
            pos += 1;
        }
    }
    let mut out = String::from_utf8_lossy(&sf).into_owned();
    if !space {
        out = out.replace(' ', "_");
    }
    if !ext.is_empty() {
        out.push('.');
        out.push_str(ext);
    }
    if out.len() > 255 {
        out = String::from_utf8_lossy(&out.as_bytes()[..255]).into_owned();
    }
    out
}

/// `remove_reserved_file_characters`.
fn remove_reserved(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '\\' => '/',
            '*' | '?' | '"' | '|' | ':' | '>' | '<' => '_',
            c => c,
        })
        .collect()
}

/// `GetFormatString` : préfixe (devant le nom, après le dernier dossier)
/// et suffixe du tampon de relecture.
pub fn format_string(format: &str, prefix: &str, suffix: &str) -> String {
    let mut f = format.to_owned();
    if !prefix.is_empty() {
        let mut p = prefix.to_owned();
        if !p.ends_with(' ') {
            p.push(' ');
        }
        let mut at = 0;
        if let Some(i) = f.rfind('/')
            && i > at
        {
            at = i + 1;
        }
        if let Some(i) = f.rfind('\\')
            && i > at
        {
            at = i + 1;
        }
        f.insert_str(at, &p);
    }
    if !suffix.is_empty() {
        if !suffix.starts_with(' ') {
            f.push(' ');
        }
        f.push_str(suffix);
    }
    remove_reserved(&f)
}

/// `GetFormatExt`.
pub fn format_ext(container: &str) -> String {
    match container {
        "fragmented_mp4" | "hybrid_mp4" => "mp4",
        "fragmented_mov" | "hybrid_mov" => "mov",
        "hls" => "m3u8",
        "mpegts" => "ts",
        c => c,
    }
    .to_owned()
}

/// `FindBestFilename` : « nom (2).ext », « nom (3).ext »… (ou « nom_2 »
/// sans espaces) tant que le fichier existe.
pub fn find_best(path: &str, no_space: bool) -> String {
    if !Path::new(path).exists() {
        return path.to_owned();
    }
    let Some(dot) = path.rfind('.') else { return path.to_owned() };
    let mut num = 2;
    loop {
        let tag = if no_space { format!("_{num}") } else { format!(" ({num})") };
        num += 1;
        let mut test = path.to_owned();
        test.insert_str(dot, &tag);
        if !Path::new(&test).exists() {
            return test;
        }
    }
}

/// `SetupAutoRemux` : MP4 enregistré en MKV puis converti.
pub fn auto_remux(container: &str, auto: bool) -> &str {
    if auto && container == "mp4" { "mkv" } else { container }
}

/// `GetOutputFilename` : `None` si le dossier n'existe pas
/// (« Output.BadPath »). Les dossiers du format sont créés.
pub fn output_filename(
    path: &str,
    container: &str,
    no_space: bool,
    overwrite: bool,
    format: &str,
    info: &NameInfo,
) -> Option<String> {
    if path.is_empty() || !Path::new(path).is_dir() {
        return None;
    }
    let mut s = path.to_owned();
    if !s.ends_with('/') && !s.ends_with('\\') {
        s.push('/');
    }
    let now = Local::now();
    s.push_str(&generate(
        &format_ext(container),
        !no_space,
        format,
        &now,
        &obs_platform::system::time_zone_name(),
        info,
    ));
    // `ensure_directory_exists`.
    if let Some(parent) = Path::new(&s).parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if !overwrite {
        s = find_best(&s, no_space);
    }
    Some(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn info() -> NameInfo {
        NameInfo { fps: (30000, 1001), base: (1920, 1080), output: (1280, 720), format: "NV12".into() }
    }

    fn at() -> DateTime<Local> {
        Local.with_ymd_and_hms(2026, 3, 7, 9, 5, 4).unwrap()
    }

    #[test]
    fn format_par_defaut_d_obs() {
        let n = generate("mkv", true, "%CCYY-%MM-%DD %hh-%mm-%ss", &at(), "", &info());
        assert_eq!(n, "2026-03-07 09-05-04.mkv");
        let n = generate("mkv", false, "%CCYY-%MM-%DD %hh-%mm-%ss", &at(), "", &info());
        assert_eq!(n, "2026-03-07_09-05-04.mkv");
    }

    #[test]
    fn codes_strftime_et_video() {
        let n = generate("", true, "%a %B %I%p %YY %FPS %CRES %ORES %VF 100%% %q", &at(), "", &info());
        assert_eq!(n, "Sat March 09AM 26 29.97 1920x1080 1280x720 NV12 100% q");
        let i = NameInfo { fps: (60, 1), ..info() };
        assert_eq!(generate("mp4", true, "%FPS", &at(), "", &i), "60.mp4");
        // `%Z` vide : le `%` disparaît, le « Z » reste.
        assert_eq!(generate("", true, "a%Zb", &at(), "", &info()), "aZb");
        assert_eq!(generate("", true, "%Z", &at(), "Paris", &info()), "Paris");
    }

    #[test]
    fn prefixe_suffixe_et_extensions() {
        assert_eq!(format_string("dossier/%CCYY", "Replay", "fin"), "dossier/Replay %CCYY fin");
        assert_eq!(format_string("a:b?c", "", ""), "a_b_c");
        assert_eq!(format_ext("hybrid_mp4"), "mp4");
        assert_eq!(format_ext("mpegts"), "ts");
        assert_eq!(format_ext("mkv"), "mkv");
        assert_eq!(auto_remux("mp4", true), "mkv");
        assert_eq!(auto_remux("hybrid_mp4", true), "hybrid_mp4");
    }

    #[test]
    fn nom_libre_suivant() {
        let dir = std::env::temp_dir().join(format!("obs-rs-noms-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("x.mkv").to_string_lossy().into_owned();
        assert_eq!(find_best(&p, false), p);
        std::fs::write(&p, b"").unwrap();
        let p2 = find_best(&p, false);
        assert!(p2.ends_with("x (2).mkv"), "{p2}");
        std::fs::write(&p2, b"").unwrap();
        assert!(find_best(&p, false).ends_with("x (3).mkv"));
        assert!(find_best(&p, true).ends_with("x_2.mkv"));
        let full = output_filename(&dir.to_string_lossy(), "hybrid_mp4", false, false, "sous/%CCYY", &info()).unwrap();
        assert!(full.ends_with(".mp4") && full.contains("sous"), "{full}");
        assert!(Path::new(&full).parent().unwrap().is_dir());
        assert!(output_filename(&dir.join("absent").to_string_lossy(), "mkv", false, false, "a", &info()).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

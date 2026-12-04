//! Compile le vrai code C d'OBS (fichiers de `libobs/` du dépôt, non
//! modifiés : obs-data, config-file, callback/…, obs-hotkey) et jansson 2.14.1 (la version d'obs-deps), pour les comparer
//! au moteur Rust.

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let root = manifest.join("../../..");
    let libobs = root.join("libobs");
    let jansson = manifest.join("c/jansson");
    let uthash = manifest.join("c/uthash");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let generated = out.join("generated");
    std::fs::create_dir_all(&generated).unwrap();

    // obsconfig.h est normalement produit par CMake.
    std::fs::write(
        generated.join("obsconfig.h"),
        "#pragma once\n#define OBS_DATA_PATH \"\"\n#define OBS_PLUGIN_PATH \"\"\n\
         #define OBS_PLUGIN_DESTINATION \"\"\n#define OBS_RELEASE_CANDIDATE 0\n#define OBS_BETA 0\n",
    )
    .unwrap();

    let jansson_srcs = [
        "dtoa.c",
        "dump.c",
        "error.c",
        "hashtable.c",
        "hashtable_seed.c",
        "load.c",
        "memory.c",
        "pack_unpack.c",
        "strbuffer.c",
        "strconv.c",
        "utf.c",
        "value.c",
        "version.c",
    ];
    let mut libobs_srcs = vec![
        "obs-data.c",
        "util/bmem.c",
        "util/base.c",
        "util/dstr.c",
        "util/lexer.c",
        "util/utf8.c",
        "util/config-file.c",
        "util/platform.c",
        "util/cf-lexer.c",
        "util/cf-parser.c",
        "callback/calldata.c",
        "callback/decl.c",
        "callback/signal.c",
        "callback/proc.c",
        "obs-properties.c",
        "obs-hotkey-name-map.c",
        "util/text-lookup.c",
    ];
    if cfg!(windows) {
        libobs_srcs.extend(["util/platform-windows.c", "util/threading-windows.c"]);
    } else {
        libobs_srcs.extend(["util/platform-nix.c", "util/threading-posix.c"]);
    }

    let mut build = cc::Build::new();
    build
        .include(&jansson)
        .include(&uthash)
        .include(&generated)
        .include(&libobs)
        .include(root.join("deps/libcaption"))
        .define("HAVE_CONFIG_H", None)
        .define("JANSSON_USING_CMAKE", None)
        .define("HAVE_OBSCONFIG_H", None)
        .define("_CRT_SECURE_NO_WARNINGS", None)
        .define("_CRT_NONSTDC_NO_WARNINGS", None)
        .warnings(false)
        .files(jansson_srcs.iter().map(|f| jansson.join(f)))
        .files(libobs_srcs.iter().map(|f| libobs.join(f)))
        .file(manifest.join("c/shim.c"))
        .file(manifest.join("c/props_fixture.c"))
        .file(manifest.join("c/hotkey_shim.c"))
        .file(manifest.join("c/module_shim.c"));

    if cfg!(windows) {
        // Table touche -> code virtuel Windows : la fonction get_virtual_key
        // d'obs-windows.c, recopiée telle quelle (le reste du fichier tire
        // trop de dépendances).
        let src = std::fs::read_to_string(libobs.join("obs-windows.c")).unwrap().replace("\r\n", "\n");
        let start = src.find("static int get_virtual_key(obs_key_t key)").expect("get_virtual_key");
        let end = start + src[start..].find("\n}\n").expect("fin de get_virtual_key") + 3;
        let vk = format!(
            "#include \"obs.h\"\n#include <windows.h>\n{}\nint hk_c_virtual_key(int key) {{ return get_virtual_key((obs_key_t)key); }}\n",
            &src[start..end]
        );
        std::fs::write(generated.join("vk_table.c"), vk).unwrap();
        build.file(generated.join("vk_table.c"));
        println!("cargo:rerun-if-changed={}", libobs.join("obs-windows.c").display());

        let pthreads = root.join("deps/w32-pthreads");
        build
            .include(&pthreads)
            .define("PTW32_STATIC_LIB", None)
            .define("HAVE_CONFIG_H", None)
            .define("UNICODE", None)
            .define("_UNICODE", None)
            .file(pthreads.join("pthread.c"));
        for lib in ["advapi32", "shell32", "ole32", "user32", "winmm", "psapi", "version", "shlwapi", "rpcrt4"] {
            println!("cargo:rustc-link-lib={lib}");
        }
    }

    build.compile("obs_c");

    println!("cargo:rerun-if-changed=c");
    println!("cargo:rerun-if-changed=build.rs");
}

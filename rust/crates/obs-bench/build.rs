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

    // Fonctions audio d'obs-source.c, recopiées telles quelles (le reste du
    // fichier tire le rendu, les images asynchrones, les transitions…).
    let source_c = std::fs::read_to_string(libobs.join("obs-source.c")).unwrap().replace("\r\n", "\n");
    let block = |start: &str, end: &str| -> String {
        let a = source_c.find(start).unwrap_or_else(|| panic!("début introuvable : {start}"));
        let b = a + source_c[a..].find(end).unwrap_or_else(|| panic!("fin introuvable : {end}"));
        source_c[a..b].to_owned()
    };
    let destroying = {
        let a = source_c.find("static inline bool destroying(").expect("destroying");
        let b = a + source_c[a..].find("\n}\n").expect("fin de destroying") + 3;
        source_c[a..b].to_owned()
    };
    let extract = [
        destroying,
        block("static inline uint64_t conv_frames_to_time(", "enum convert_type {"),
        block("static inline struct obs_audio_data *filter_async_audio(", "void remove_async_frame("),
        block("static float get_source_volume(", "bool obs_source_audio_pending("),
    ]
    .join("\n");
    std::fs::write(generated.join("source_audio_extract.c"), extract).unwrap();
    println!("cargo:rerun-if-changed={}", libobs.join("obs-source.c").display());
    println!("cargo:rerun-if-changed={}", libobs.join("obs-audio.c").display());
    println!("cargo:rerun-if-changed={}", libobs.join("media-io/audio-io.c").display());
    build.file(manifest.join("c/audio_shim.c"));

    // Faders et vumètres d'obs-audio-controls.c (sans l'attache aux sources,
    // qui tire les signaux et les rappels de capture).
    let controls_c = std::fs::read_to_string(libobs.join("obs-audio-controls.c")).unwrap().replace("\r\n", "\n");
    let cblock = |start: &str, end: &str| -> String {
        let a = controls_c.find(start).unwrap_or_else(|| panic!("début introuvable : {start}"));
        let b = a + controls_c[a..].find(end).unwrap_or_else(|| panic!("fin introuvable : {end}"));
        controls_c[a..b].to_owned()
    };
    let controls = [
        cblock("#define CLAMP(", "static void signal_volume_changed("),
        cblock("static int get_nr_channels_from_audio_data(", "static void volmeter_source_data_received("),
        cblock("bool obs_fader_set_db(", "bool obs_fader_attach_source("),
    ]
    .join("\n");
    std::fs::write(generated.join("controls_extract.c"), controls).unwrap();
    println!("cargo:rerun-if-changed={}", libobs.join("obs-audio-controls.c").display());
    build.file(manifest.join("c/controls_shim.c"));

    // Filtres audio d'obs-filters : chaque fichier est inclus tel quel par
    // une cale (c/filters_*.c), qui ne remplace que les appels au moteur.
    let filters = root.join("plugins/obs-filters");
    build.include(&filters);
    build.include(filters.join("rnnoise/include"));
    build.include(manifest.join("c/speexdsp/include"));
    for f in ["filters_simple.c", "filters_compressor.c", "filters_limiter.c", "filters_expander.c", "filters_noise.c"]
    {
        build.file(manifest.join("c").join(f));
        println!("cargo:rerun-if-changed={}", manifest.join("c").join(f).display());
    }
    for f in [
        "gain-filter.c",
        "invert-audio-polarity.c",
        "noise-gate-filter.c",
        "compressor-filter.c",
        "limiter-filter.c",
        "expander-filter.c",
        "eq-filter.c",
        "noise-suppress-filter.c",
    ] {
        println!("cargo:rerun-if-changed={}", filters.join(f).display());
    }

    // RNNoise fourni avec OBS (plugins/obs-filters/rnnoise), compilé comme
    // le fait cmake/rnnoise.cmake : COMPILE_OPUS, sans config.h.
    let rnnoise = filters.join("rnnoise");
    let rnnoise_srcs = ["celt_lpc.c", "denoise.c", "kiss_fft.c", "pitch.c", "rnn.c", "rnn_data.c"];
    cc::Build::new()
        .include(rnnoise.join("include"))
        .include(rnnoise.join("src"))
        .define("COMPILE_OPUS", None)
        .define("_CRT_SECURE_NO_WARNINGS", None)
        .warnings(false)
        .files(rnnoise_srcs.iter().map(|f| rnnoise.join("src").join(f)))
        .compile("obs_rnnoise");
    println!("cargo:rerun-if-changed={}", rnnoise.display());

    // speexdsp 1.2.1 d'obs-deps (c/speexdsp, fichiers du préprocesseur),
    // compilé comme le CMakeLists d'obs-deps : config.h de win32, donc
    // virgule flottante et FFT smallft.
    let speexdsp = manifest.join("c/speexdsp");
    // Types de speexdsp hors de Windows (produits par configure).
    std::fs::write(
        generated.join("speexdsp_config_types.h"),
        "#pragma once\n#include <stdint.h>\ntypedef int16_t spx_int16_t;\ntypedef uint16_t spx_uint16_t;\n\
         typedef int32_t spx_int32_t;\ntypedef uint32_t spx_uint32_t;\n",
    )
    .unwrap();
    cc::Build::new()
        .include(speexdsp.join("libspeexdsp"))
        .include(speexdsp.join("include"))
        .include(speexdsp.join("include/speex"))
        .include(speexdsp.join("win32"))
        .include(&generated)
        .define("HAVE_CONFIG_H", None)
        .define("_CRT_SECURE_NO_WARNINGS", None)
        .warnings(false)
        .files(
            ["preprocess.c", "filterbank.c", "fftwrap.c", "smallft.c"]
                .iter()
                .map(|f| speexdsp.join("libspeexdsp").join(f)),
        )
        .file(manifest.join("c/speexdsp_echo_stub.c"))
        .compile("obs_speexdsp");
    println!("cargo:rerun-if-changed={}", speexdsp.display());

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
        for lib in ["advapi32", "avrt", "shell32", "ole32", "user32", "winmm", "psapi", "version", "shlwapi", "rpcrt4"]
        {
            println!("cargo:rustc-link-lib={lib}");
        }
    }

    build.compile("obs_c");

    // Assistant de configuration automatique : les fonctions de calcul
    // d'`AutoConfigTestPage.cpp`, extraites du fichier tel quel ; seul
    // `wiz` (la fenêtre Qt) devient un paramètre aux mêmes champs.
    let wizard = root.join("frontend/wizards/AutoConfigTestPage.cpp");
    let src = std::fs::read_to_string(&wizard).unwrap().replace("\r\n", "\n");
    let grab = |from: &str, to: &str| {
        let a = src.find(from).unwrap_or_else(|| panic!("{from}"));
        let b = a + src[a..].find(to).unwrap_or_else(|| panic!("{to}"));
        src[a..b].to_owned()
    };
    let math = grab("static long double EstimateBitrateVal", "bool AutoConfigTestPage::TestSoftwareEncoding");
    let hardware = grab(
        "void AutoConfigTestPage::FindIdealHardwareResolution()",
        "void AutoConfigTestPage::TestStreamEncoderThread",
    )
    .replacen(
        "void AutoConfigTestPage::FindIdealHardwareResolution()",
        "static void FindIdealHardwareResolution(Wiz *wiz)",
        1,
    );
    let closest = grab("void set_closest_res", "void AutoConfigTestPage::FinalizeResults");
    let cpp = format!(
        "#include <cmath>\n#include <cstdlib>\n#include <cstddef>\n#include <vector>\nusing namespace std;\n\
         struct obs_service_resolution {{ int cx; int cy; }};\n\
         static int g_pcores = 4;\nstatic int os_get_physical_cores(void) {{ return g_pcores; }}\n\
         struct AutoConfig {{\n\tenum class Type {{ Invalid, Streaming, Recording, VirtualCam }};\n\
         \tenum class Encoder {{ x264, NVENC, QSV, AMD, Apple, Stream }};\n}};\n\
         struct Wiz {{\n\tint baseResolutionCX, baseResolutionCY;\n\tAutoConfig::Encoder streamingEncoder;\n\
         \tAutoConfig::Type type;\n\tint idealBitrate;\n\tint specificFPSNum, specificFPSDen;\n\tbool preferHighFPS;\n\
         \tint idealResolutionCX, idealResolutionCY, idealFPSNum, idealFPSDen;\n}};\n\
         {math}\n{hardware}\n{closest}\n\
         extern \"C\" double ac_c_min_bitrate(int cx, int cy, int n, int d) {{ return (double)EstimateMinBitrate(cx, cy, n, d); }}\n\
         extern \"C\" double ac_c_upper_bitrate(int cx, int cy, int n, int d) {{ return (double)EstimateUpperBitrate(cx, cy, n, d); }}\n\
         extern \"C\" void ac_c_calc_base_res(int *cx, int *cy) {{ CalcBaseRes(*cx, *cy); }}\n\
         extern \"C\" void ac_c_closest(int *cx, int *cy, const int *list, size_t count) {{\n\
         \tvector<obs_service_resolution> v(count);\n\tfor (size_t i = 0; i < count; i++) {{ v[i].cx = list[i * 2]; v[i].cy = list[i * 2 + 1]; }}\n\
         \tset_closest_res(*cx, *cy, v.data(), count);\n}}\n\
         extern \"C\" void ac_c_hardware(int pcores, int bcx, int bcy, int nvenc, int recording, int ideal, int sn, int sd, int prefer, int *out) {{\n\
         \tg_pcores = pcores;\n\tWiz w = {{}};\n\tw.baseResolutionCX = bcx; w.baseResolutionCY = bcy;\n\
         \tw.streamingEncoder = nvenc ? AutoConfig::Encoder::NVENC : AutoConfig::Encoder::QSV;\n\
         \tw.type = recording ? AutoConfig::Type::Recording : AutoConfig::Type::Streaming;\n\
         \tw.idealBitrate = ideal; w.specificFPSNum = sn; w.specificFPSDen = sd; w.preferHighFPS = prefer != 0;\n\
         \tFindIdealHardwareResolution(&w);\n\tout[0] = w.idealResolutionCX; out[1] = w.idealResolutionCY; out[2] = w.idealFPSNum; out[3] = w.idealFPSDen;\n}}\n"
    );
    std::fs::write(generated.join("autoconfig_math.cpp"), cpp).unwrap();
    cc::Build::new().cpp(true).warnings(false).file(generated.join("autoconfig_math.cpp")).compile("obs_autoconfig");
    println!("cargo:rerun-if-changed={}", wizard.display());

    // libcaption (sous-titres de la diffusion), appelée comme `add_caption`.
    let libcaption = root.join("deps/libcaption");
    let mut caption = cc::Build::new();
    caption.include(&libcaption).include(libcaption.join("caption")).warnings(false);
    caption.define("_CRT_SECURE_NO_WARNINGS", None);
    for f in
        ["caption.c", "cea708.c", "eia608.c", "eia608_charmap.c", "eia608_from_utf8.c", "mpeg.c", "utf8.c", "xds.c"]
    {
        caption.file(libcaption.join("src").join(f));
    }
    caption.file(manifest.join("c/caption_shim.c")).compile("obs_libcaption");
    println!("cargo:rerun-if-changed={}", libcaption.display());

    println!("cargo:rerun-if-changed=c");
    println!("cargo:rerun-if-changed=build.rs");
}

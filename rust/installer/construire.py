"""Construit l'installateur d'obs-rs-studio.

    python installer/construire.py [--obs DOSSIER] [--cible DOSSIER] [--sans-compiler]

1. compile le programme (`cargo build --release`) ;
2. rassemble les composants d'OBS Studio dont il se sert (`--obs`, par
   défaut l'OBS installé) ;
3. lance Inno Setup.

Résultat dans `<cible>/installateur` : l'installateur, le programme seul
(téléchargé par les mises à jour, `updates.rs`) et leurs empreintes.
"""

import argparse
import hashlib
import os
import pathlib
import re
import shutil
import subprocess
import sys

RUST = pathlib.Path(__file__).resolve().parent.parent

# Ce que le programme ouvre dans le dossier d'OBS.
BIN = [
    "avcodec-62.dll", "avdevice-62.dll", "avfilter-11.dll", "avformat-62.dll", "avutil-60.dll",
    "swresample-6.dll", "swscale-9.dll", "datachannel.dll", "libcurl.dll", "librist.dll",
    "libx264-164.dll", "srt.dll", "zlib.dll", "w32-pthreads.dll", "obs-nvenc-test.exe",
]
# obs-browser-page.exe et le moteur Chromium (CEF) qu'il charge.
NAVIGATEUR = [
    "chrome_100_percent.pak", "chrome_200_percent.pak", "chrome_elf.dll", "icudtl.dat", "libEGL.dll",
    "libGLESv2.dll", "libcef.dll", "obs-browser-page.exe", "resources.pak", "v8_context_snapshot.bin", "locales",
]
# Présents seulement dans certaines versions de CEF.
FACULTATIF = {"avdevice-62.dll", "avfilter-11.dll", "w32-pthreads.dll", "chrome_elf.dll"}
DONNEES = ["obs-studio", "obs-plugins/win-capture", "obs-plugins/win-dshow", "obs-plugins/obs-filters",
           "obs-plugins/frontend-tools", "obs-plugins/rtmp-services"]


def copier(src: pathlib.Path, dst: pathlib.Path):
    ignore = shutil.ignore_patterns("*.pdb")
    if src.is_dir():
        shutil.copytree(src, dst, ignore=ignore, dirs_exist_ok=True)
    else:
        dst.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(src, dst)


def composants(obs: pathlib.Path, dst: pathlib.Path):
    if dst.exists():
        shutil.rmtree(dst)
    manque = []
    paires = [(f"bin/64bit/{f}",) * 2 for f in BIN]
    paires += [(f"obs-plugins/64bit/{f}",) * 2 for f in NAVIGATEUR]
    paires += [(f"data/{d}",) * 2 for d in DONNEES]
    for a, b in paires:
        src = obs / a
        if src.exists():
            copier(src, dst / b)
        elif src.name not in FACULTATIF:
            manque.append(a)
    if manque:
        sys.exit("Composants absents de " + str(obs) + " :\n  " + "\n  ".join(manque))
    # Licence : les composants sont ceux d'OBS Studio (GPL 2 ou plus récente).
    copier(RUST.parent / "COPYING", dst / "COPYING")
    (dst / "LISEZ-MOI.txt").write_text(
        "Bibliothèques et données d'OBS Studio (https://obsproject.com), sous licence GPL 2\n"
        "ou plus récente (voir COPYING). Leur code source : https://github.com/obsproject/obs-studio\n"
        "et https://github.com/obsproject/obs-deps. Chromium Embedded Framework : licence BSD.\n",
        encoding="utf-8")


def version() -> str:
    m = re.search(r'(?m)^version = "([^"]+)"', (RUST / "Cargo.toml").read_text(encoding="utf-8"))
    return m.group(1)


def iscc() -> str:
    for d in [os.environ.get("LOCALAPPDATA", "") + r"\Programs", os.environ.get("ProgramFiles(x86)", ""),
              os.environ.get("ProgramFiles", "")]:
        p = pathlib.Path(d) / "Inno Setup 6" / "ISCC.exe"
        if p.is_file():
            return str(p)
    sys.exit("Inno Setup 6 introuvable : winget install JRSoftware.InnoSetup")


def main():
    a = argparse.ArgumentParser()
    a.add_argument("--obs", default=r"C:\Program Files\obs-studio")
    a.add_argument("--cible", default=str(RUST / "target"))
    a.add_argument("--sans-compiler", action="store_true")
    o = a.parse_args()
    cible = pathlib.Path(o.cible).resolve()
    env = dict(os.environ, CARGO_TARGET_DIR=str(cible))
    # LuaJIT : son script de compilation cherche des programmes dans le
    # dossier courant.
    env.pop("NoDefaultCurrentDirectoryInExePath", None)
    if not o.sans_compiler:
        subprocess.run(["cargo", "build", "--release", "-p", "obs-app", "--bin", "obs-rs-studio"],
                       cwd=RUST, env=env, check=True)
    exe = cible / "release" / "obs-rs-studio.exe"
    sortie = cible / "installateur"
    sortie.mkdir(parents=True, exist_ok=True)
    comp = cible / "composants"
    composants(pathlib.Path(o.obs), comp)
    v = version()
    subprocess.run([iscc(), "/Qp", f"/DVersion={v}", f"/DProgramme={exe}", f"/DComposants={comp}",
                    f"/DSortie={sortie}", str(RUST / "installer" / "obs-rs-studio.iss")], check=True)
    seul = sortie / f"obs-rs-studio-{v}.exe"
    shutil.copy2(exe, seul)
    for f in [sortie / f"Installation-OBS-Rust-{v}.exe", seul]:
        h = hashlib.sha256(f.read_bytes()).hexdigest()
        print(f"{h}  {f.name}  {f.stat().st_size / 1e6:.1f} Mo")


if __name__ == "__main__":
    main()

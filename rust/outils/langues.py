"""Construit crates/obs-app/data/langues/textes.bin.

Les textes de l'interface sont écrits en français dans le code. Ce script
les retrouve dans les traductions d'OBS (fr-FR.ini et les 76 autres langues
du dépôt), y ajoute `crates/obs-app/data/langues/en.tsv` (anglais des textes
propres à ce logiciel), et range le tout en JSON compressé (zlib).

    python -X utf8 outils/langues.py            construit le fichier
    python -X utf8 outils/langues.py --manque   liste les textes sans anglais
"""
import glob, json, os, re, sys, zlib

ICI = os.path.dirname(os.path.abspath(__file__))
R = os.path.normpath(os.path.join(ICI, "..", "..")).replace("\\", "/") + "/"
DATA = R + "rust/crates/obs-app/data/langues/"


def ini(p):
    d = {}
    for l in open(p, encoding="utf-8-sig"):
        m = re.match(r'\s*([^=\s]+)\s*=\s*"(.*)"\s*$', l.rstrip("\n"))
        if m:
            d[m.group(1)] = m.group(2).replace('\\"', '"').replace("\\n", "\n")
    return d


MARQUE = re.compile(r"%(\d+)|%[sdlu]+|%\.?\d*f")


def normal(s):
    """Comme `langue.rs` : espaces insécables et apostrophes ramenés aux simples."""
    return s.replace("\u00a0", " ").replace("\u202f", " ").replace("’", "'").strip()


def cle(v):
    """Texte d'OBS en clé : sans raccourci `&`, marques en `{}` ; numéros des marques dans l'ordre."""
    v = re.sub(r"&(?=\w)", "", v)
    nums = [m.group(1) or "" for m in MARQUE.finditer(v)]
    return normal(MARQUE.sub("{}", v).replace("%%", "%")), nums


def cible(v, nums):
    """Traduction d'OBS : marques en `{0}`, `{1}`… d'après leur place en français."""
    v = re.sub(r"&(?=\w)", "", v).replace("&&", "&")
    it = iter(range(99))

    def f(m):
        if m.group(1):
            return "{%d}" % nums.index(m.group(1)) if m.group(1) in nums else ""
        return "{%d}" % next(it)

    return MARQUE.sub(f, v).replace("%%", "%").strip()


def chaines(s):
    """Littéraux d'un fichier Rust, hors commentaires."""
    out, i, n = [], 0, len(s)
    while i < n:
        c = s[i]
        if s.startswith("//", i):
            j = s.find("\n", i)
            i = n if j < 0 else j
        elif s.startswith("/*", i):
            j = s.find("*/", i)
            i = n if j < 0 else j + 2
        elif c == "'":
            m = re.match(r"'(\\.[^']*|[^'\\])'", s[i:i + 14])
            i += m.end() if m else 1
        elif c in "rb" and not (i and (s[i - 1].isalnum() or s[i - 1] == "_")) and (m := re.match(r'b?r(#*)"', s[i:i + 8])):
            fin = '"' + m.group(1)
            i = s.find(fin, i + m.end()) + len(fin)
        elif c == '"':
            j = i + 1
            while s[j] != '"':
                j += 2 if s[j] == "\\" else 1
            out.append((i, s[i + 1:j]))
            i = j + 1
        else:
            i += 1
    return out


def clair(t):
    t = re.sub(r"\\\r?\n\s*", "", t)
    for a, b in (('\\"', '"'), ("\\n", "\n"), ("\\t", "\t"), ("\\'", "'"), ("\\u{a0}", " "), ("\\\\", "\\")):
        t = t.replace(a, b)
    return t


JOURNAL = re.compile(
    r"(log::\w+!\(|panic!\(|assert\w*!\([^\"]*|expect\(|eprintln!\(|unreachable!\(|env\(|get_string\(|get_bool\("
    r"|get_int\(|set_\w+\(|\.get\()\s*$"
)


def textes():
    """Textes de l'interface, marques de format en `{}`."""
    out = {}
    for f in sorted(glob.glob(R + "rust/crates/obs-app/src/**/*.rs", recursive=True)):
        b = os.path.basename(f)
        if b in ("ui_tests.rs", "ws_requests.rs", "shader_convert.rs", "journal.rs", "scripting_gfx.rs"):
            continue
        s = open(f, encoding="utf-8").read()
        i = re.search(r"#\[cfg\(test\)\]\s*(pub\(crate\) )?mod \w+ \{", s)
        for pos, t in chaines(s[:i.start()] if i else s):
            if JOURNAL.search(s[max(0, pos - 60):pos]):
                continue
            t = re.sub(r"\{[a-z_0-9]*(:[^{}]*)?\}", "{}", clair(t))
            t = re.sub(r"[\ue000-\uf8ff]", "", t).strip()
            t = normal(MARQUE.sub("{}", re.sub(r"^(\{\}\s{2,})+|\s{2,}\{\}$", "", t)))
            if re.search(r"[A-Za-zÀ-ÿ]{2}", t):
                out.setdefault(t, b)
    return out


def francais(t):
    if re.search(r"[À-ÿœ«»]", t):
        return True
    mots = set(re.findall(r"[a-z']+", t.lower()))
    return " " in t and bool(mots & set("le la les un une des du de et ou par pour avec sans sur dans est pas au aux en ce "
                                        "cette vos votre ne plus tous tout son".split()))


def main():
    T = textes()
    # Anglais propre à ce logiciel : « français<TAB>anglais ».
    propre = {}
    for l in open(DATA + "en.tsv", encoding="utf-8"):
        l = l.rstrip("\n")
        if l and not l.startswith("#"):
            a, b = l.split("\t")
            it = iter(range(99))
            b = re.sub(r"\{\}", lambda m: "{%d}" % next(it), b.replace("\\n", "\n"))
            propre[normal(a.replace("\\n", "\n"))] = b
    dossiers = {os.path.dirname(p) for p in glob.glob(R + "frontend/data/locale/fr-FR.ini")
                + glob.glob(R + "plugins/**/locale/fr-FR.ini", recursive=True)
                + glob.glob(R + "frontend/plugins/**/locale/fr-FR.ini", recursive=True)}
    # Clé française -> (dossier, clé d'OBS, marques) ; l'interface d'abord.
    obs = {}
    for d in sorted(dossiers, key=lambda d: (not d.replace("\\", "/").endswith("frontend/data/locale"), d)):
        # fr-FR.ini ne reprend pas les textes pareils en anglais (« Sources »).
        for k, v in {**ini(d + "/en-US.ini"), **ini(d + "/fr-FR.ini")}.items():
            c, nums = cle(v)
            obs.setdefault(c, []).append((d, k, nums))
    # Les textes de la fenêtre principale d'abord (« Scènes » : le dock, pas
    # le titre de la fenêtre).
    for l in obs.values():
        l.sort(key=lambda x: not x[1].startswith("Basic."))
    cles = sorted(set(propre) | (set(T) & set(obs)))
    # Textes propres à ce logiciel dont l'anglais existe aussi dans OBS
    # (« Audio Mixer ») : les autres langues viennent de là.
    pont = {}
    for d in sorted(dossiers, key=lambda d: (not d.replace("\\", "/").endswith("frontend/data/locale"), d)):
        for k, v in ini(d + "/en-US.ini").items():
            c, nums = cle(v)
            pont.setdefault(c.lower(), []).append((d, k, nums))
    # Un texte français pour plusieurs clés d'OBS (« Commandes » : Controls,
    # Commands) : celles qui disent comme notre anglais, sinon les plus
    # nombreuses.
    anglais = {d: {k: cle(v)[0].lower() for k, v in ini(d + "/en-US.ini").items()} for d in dossiers}
    for c, l in list(obs.items()):
        dit = [anglais[d].get(k, "") for d, k, _ in l]
        if c in propre:
            l = [x for x, e in zip(l, dit) if e == normal(propre[c]).lower()]
            if not l and "--ecarts" in sys.argv:
                print("|", c, "|", propre[c], "|", set(dit))
        elif len(l) > 1:
            plus = max(dit, key=dit.count)
            l = [x for x, e in zip(l, dit) if e == plus]
        if l:
            obs[c] = l
        else:
            del obs[c]
    for c, v in propre.items():
        if "{}" not in c and c not in obs and (l := pont.get(normal(v).lower())):
            obs[c] = l
    noms = {}
    for l in open(R + "frontend/data/locale.ini", encoding="utf-8-sig"):
        if m := re.match(r"\[(.+)\]", l):
            tag = m.group(1)
        elif m := re.match(r"Name=(.+)", l):
            noms[tag] = m.group(1).strip()
    langues = {}
    for tag in noms:
        if tag == "fr-FR":
            continue
        fichiers = {d: ini(f"{d}/{tag}.ini") for d in dossiers if os.path.exists(f"{d}/{tag}.ini")}
        l = []
        for c in cles:
            v = None
            if tag == "en-US" and c in propre:
                v = propre[c]
            elif c in obs:
                for d, k, nums in obs[c]:
                    v = fichiers.get(d, {}).get(k)
                    v = cible(v, nums) if v else None
                    # Une marque de trop (il y en a dans les fichiers d'OBS) : texte écarté.
                    if v and any(int(m) >= len(nums) for m in re.findall(r"\{(\d+)\}", v)):
                        v = None
                    if v:
                        break
            l.append(v if v and v != c else None)
        langues[tag] = l
    # Trous de l'anglais et nombre de textes traduits.
    en = dict(zip(cles, langues["en-US"]))
    manque = [t for t in T if francais(t) and t not in en]
    if "--manque" in sys.argv:
        for t in manque:
            print(T[t], "\t", t.replace("\n", "\\n"))
    doc = {"noms": noms, "cles": cles, "langues": langues}
    z = zlib.compress(json.dumps(doc, ensure_ascii=False, separators=(",", ":")).encode(), 9)
    open(DATA + "textes.bin", "wb").write(z)
    print(f"{len(cles)} textes, {len(langues)} langues, {len(z) // 1024} Ko, sans anglais : {len(manque)}")


main()

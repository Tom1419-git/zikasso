#!/usr/bin/env python3
"""Relève les textes affichés par l'interface et le serveur.

    python3 tests/textes.py            liste les textes sans traduction (rien = tout est traduit)
    python3 tests/textes.py --tout     liste tous les textes relevés
"""
import html, json, pathlib, re, sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
LETTER = "A-Za-zÀ-ÿœŒ"


def js_strings(src):
    """Chaînes et morceaux de gabarits d'un programme JavaScript, hors commentaires et expressions régulières."""
    out, i, n = [], 0, len(src)

    def template(i):
        buf = ""
        while i < n and src[i] != "`":
            if src.startswith("\\u", i): buf += chr(int(src[i + 2:i + 6], 16)); i += 6; continue
            if src[i] == "\\": buf += " " if src[i + 1] == "n" else src[i + 1]; i += 2; continue
            if src.startswith("${", i):
                buf += "\x00"
                i = code(i + 2, "}") + 1
                continue
            buf += src[i]; i += 1
        out.append(buf)
        return i + 1

    def code(i, end=None):
        depth, last = 0, ""
        while i < n:
            c = src[i]
            if src.startswith("//", i): i = src.find("\n", i); i = n if i < 0 else i; continue
            if src.startswith("/*", i): i = src.index("*/", i) + 2; continue
            if c in "'\"":
                j, buf = i + 1, ""
                while src[j] != c:
                    if src[j] == "\\": buf += src[j + 1]; j += 2
                    else: buf += src[j]; j += 1
                out.append(buf); i = j + 1; last = "x"; continue
            if c == "`": i = template(i + 1); last = "x"; continue
            if c == "/" and (last in "(,=:[!&|?{};>" or last == ""):
                j, cls = i + 1, False
                while src[j] != "/" or cls:
                    if src[j] == "\\": j += 1
                    elif src[j] == "[": cls = True
                    elif src[j] == "]": cls = False
                    j += 1
                i = j + 1; last = "x"; continue
            if end and c == "{": depth += 1
            if end and c == end:
                if depth == 0: return i
                depth -= 1
            if not c.isspace(): last = c
            i += 1
        return i

    code(0)
    return out


def html_texts(s):
    s = re.sub(r"<!--.*?-->|<style.*?</style>", "", s, flags=re.S)
    for m in re.finditer(r"""\b(?:title|aria-label|placeholder|alt|content)="([^"]*)\"""", s):
        yield m[1]
    yield from re.sub(r"<[^>]*(?:>|$)", "\x01", s).split("\x01")


def pieces(text):
    for t in html.unescape(text).split("\x00"):
        t = re.sub(r"\s+", " ", t).strip(" ·,:.()%/+\"«»")
        if re.search(f"[{LETTER}]{{2}}", t): yield t


CODE = re.compile(r"^[a-z][\w.-]*$|^[#./&?]|^[\w-]+/|[{};=<>]|^(?:[a-z-]+ )*[a-z]+-[a-z-]+$|^https?:|var\(|^\w+\(|/api/|^M\d")


def interface():
    found = {}
    for f in sorted((ROOT / "static").iterdir()):
        if not f.is_file() or f.suffix not in (".html", ".js", ".rs"): continue
        s = f.read_text()
        if f.suffix == ".html":
            scripts = re.findall(r"<script[^>]*>(.*?)</script>", s, re.S)
            texts = list(html_texts(re.sub(r"<script.*?</script>", "", s, flags=re.S)))
        elif f.suffix == ".js": scripts, texts = [s], []
        else: continue
        for src in scripts:
            for lit in js_strings(src): texts += list(html_texts(lit)) if "<" in lit or '="' in lit else [lit]
        for t in texts:
            for p in pieces(t):
                if not CODE.search(p): found.setdefault(p, f.name)
    return found


def server():
    found = {}
    for f in sorted((ROOT / "src").iterdir()):
        s = f.read_text().split("#[cfg(test)]\nmod")[0]
        s = re.sub(r"^\s*//.*$", "", s, flags=re.M)
        for m in re.finditer(r'"((?:[^"\\]|\\.)*)"', s):
            line = s[s.rfind("\n", 0, m.start()) + 1:m.start()]
            if re.search(r"println!|expect\(|panic!|assert", line): continue
            t = m[1]
            shown = re.search(r"(?:err|bad|refuse)\(|detail\s*[:=]|detail\) =", line)
            if (shown and re.match("[A-ZÀ-Ý]", t)) or " " in t and re.search(f"[à-ÿœ]|\\b(?:le|la|les|un|une|des|est|pas|dans|pour|ton|ce|cette|du|en|sans)\\b", t): found.setdefault(t, f.name)
    return found


FRENCH = re.compile(r"[àâçéèêëîïôùûœÀÂÇÉÈÊÎÔ]|\b(?:le|la|les|des|du|une|est|pas|dans|pour|avec|ton|ta|tes|sur|aux|cette|ce|ces|et|ou|dont|déjà|sans|puis|depuis|titres?|écoute|lecture|lire|ajouter|playlists de)\b", re.I)


def missing():
    words = json.loads((ROOT / "langues/en.json").read_text())
    known = {p for k in words["textes"] for p in pieces(k)} | set(words["identiques"])
    code = "\n".join(words["code"]).replace("\\n", " ")
    for t, f in interface().items():
        if t not in known and t not in code: yield f, t
    forms = [re.compile(".*".join(map(re.escape, re.split(r"\{\}", k)))) for k in words["serveur"]]
    for t, f in server().items():
        plain = re.sub(r"\{[^{}]*\}", "x", t).replace("indexeurx actifx", "indexeurs actifs").replace("titrex ajoutéx", "titres ajoutés")
        if t not in words["identiques"] and not any(r.fullmatch(plain) for r in forms): yield f, t


if __name__ == "__main__":
    lines = [(f, t) for t, f in {**interface(), **server()}.items()] if "--tout" in sys.argv else list(missing())
    for f, t in lines: print(f"{f}\t{t}")
    if "--tout" not in sys.argv:
        if lines: sys.exit("Textes sans traduction : ajoute-les dans langues/en.json (ou dans « identiques » s'ils ne changent pas).")
        print("Tous les textes de l'interface et du serveur sont traduits.")

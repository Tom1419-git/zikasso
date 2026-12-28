#!/usr/bin/env python3
"""Étiquetage des fichiers reçus par le serveur (titre, artiste, album, année, pochette).

  tagger.py lookup ARTISTE TITRE            -> fiche officielle en JSON
  tagger.py tag FICHIER [ARTISTE TITRE]     -> réécrit les tags, sans toucher à l'audio

Codes : 0 = fait, 2 = aucune fiche sûre (fichier laissé tel quel), 1 = erreur.
"""
import hashlib, json, os, re, subprocess, sys, tempfile, time, unicodedata
import urllib.parse, urllib.request

DATA = os.environ.get("APP_TAG_DATA", "/data")
VARIANTS = {"live", "remix", "slowed", "sped", "acoustic", "instrumental", "karaoke", "cover",
            "nightcore", "reverb", "8d", "edit", "mashup", "demo", "reprise", "stripped", "unplugged"}
NOISE = re.compile(r"\s*[(\[][^)\]]*\b(remaster(ed)?|feat|ft|featuring|mono|stereo|explicit|deluxe|anniversary|bonus track|album version|original mix)\b[^)\]]*[)\]]", re.I)
TAIL = re.compile(r"\s+-\s+(\d{4}\s+)?(remaster(ed)?|mono|stereo|bonus track)\b.*$", re.I)
COMPIL = re.compile(r"\b(best of|greatest|hits|collection|anthology|essential|now that|top \d+|playlist|tribute|karaoke|lullaby|made famous|various|mix|vol\.?|songs of|movie|summer|sped up|slowed|a foot in the door|8-tracks|later years|echoes: )", re.I)


def norm(s):
    s = (s or "").lower()
    for a, b in (("ø", "o"), ("æ", "ae"), ("œ", "oe"), ("ß", "ss"), ("ł", "l"), ("đ", "d"), ("’", "'"), ("&", " and ")):
        s = s.replace(a, b)
    s = unicodedata.normalize("NFKD", s).encode("ascii", "ignore").decode()
    return " ".join(re.sub(r"[^a-z0-9]+", " ", s).split())


def clean(t):
    return TAIL.sub("", NOISE.sub("", t or "")).strip() or (t or "").strip()


def variants(t):
    return {w for w in norm(t).split() if w in VARIANTS}


def primary(a):
    return norm(re.split(r"[,;&•/]| feat| ft\.| x | with | vs", a or "", maxsplit=1, flags=re.I)[0] or a)


def same_track(title, artist, cand_title, cand_artist):
    a, c = primary(artist), norm(cand_artist)
    return (norm(clean(title)) == norm(clean(cand_title)) and variants(title) == variants(cand_title)
            and bool(a) and f" {a} " in f" {c} ")


def get(url):
    for i in range(3):
        try:
            req = urllib.request.Request(url, headers={"User-Agent": os.environ.get("APP_USER_AGENT", "serveur-musique/1.0")})
            r = json.load(urllib.request.urlopen(req, timeout=12))
            if "error" not in r:
                return r
        except Exception:
            pass
        time.sleep(1 + i)
    return {}


def deezer(artist, title, duration):
    q = urllib.parse.quote(f"{re.split(r'[,;&•]', artist)[0].strip()} {clean(title)}")
    hits, seen = [], set()
    for d in get(f"https://api.deezer.com/search?limit=40&q={q}").get("data", []):
        if not same_track(title, artist, d["title"], d["artist"]["name"]) or d["album"]["id"] in seen:
            continue
        if duration and abs(d["duration"] - duration) > max(20, duration * 0.12):
            continue
        seen.add(d["album"]["id"])
        hits.append(d)
    return hits


def rank(album, year, kind, wanted_album):
    """Plus petit = meilleur : album d'origine, puis édition la plus simple et la plus ancienne."""
    return (norm(clean(album)) != norm(clean(wanted_album or "")) or bool(COMPIL.search(album)),
            bool(COMPIL.search(album)) or bool(re.search(r"\blive\b", album, re.I)),
            {"album": 0, "ep": 1}.get(kind, 2), bool(re.search(r"deluxe|edition|remaster|anniversary|expanded|version", album, re.I)),
            year or 9999, len(album))


def lookup(artist, title, duration=0, wanted_album=""):
    best = None
    for d in sorted(deezer(artist, title, duration), key=lambda d: (bool(COMPIL.search(d["album"]["title"])), len(d["album"]["title"])))[:8]:
        a = get(f"https://api.deezer.com/album/{d['album']['id']}")
        if not a or norm(a.get("artist", {}).get("name")) in ("various artists", "multi interpretes"):
            continue
        year = int((a.get("release_date") or "0")[:4] or 0)
        k = rank(a["title"], year, a.get("record_type"), wanted_album)
        if best is None or k < best[0]:
            best = (k, d, a, year)
    if best:
        _, d, a, year = best
        t = get(f"https://api.deezer.com/track/{d['id']}")
        names = [c["name"] for c in t.get("contributors", []) if c.get("role") == "Main"] or [d["artist"]["name"]]
        return finish({"title": clean(d["title"]) if not re.search(r"feat|ft\.", d["title"], re.I) else TAIL.sub("", d["title"]),
                       "artist": names[0] if len(names) == 1 else ", ".join(names[:-1]) + " & " + names[-1],
                       "album": clean(a["title"]), "album_artist": a["artist"]["name"], "date": str(year or ""),
                       "track": t.get("track_position") or "", "disc": t.get("disk_number") or 1,
                       "cover": a.get("cover_xl") or "", "duration": d["duration"]})
    q = urllib.parse.quote(f"{artist} {clean(title)}")
    for s in get(f"https://itunes.apple.com/search?entity=song&limit=25&term={q}").get("results", []):
        dur = (s.get("trackTimeMillis") or 0) // 1000
        if same_track(title, artist, s.get("trackName"), s.get("artistName")) and not COMPIL.search(s.get("collectionName", "")) \
                and not (duration and abs(dur - duration) > max(20, duration * 0.12)):
            return finish({"title": clean(s["trackName"]), "artist": s["artistName"],
                           "album": clean(re.sub(r" - (Single|EP)$", "", s["collectionName"])),
                           "album_artist": s.get("collectionArtistName") or s["artistName"],
                           "date": s.get("releaseDate", "")[:4], "track": s.get("trackNumber") or "", "disc": s.get("discNumber") or 1,
                           "cover": s.get("artworkUrl100", "").replace("100x100bb", "1000x1000bb"), "duration": dur})
    return None


def finish(m):
    """Un album déjà connu garde la même écriture et la même année : il ne se dédouble jamais."""
    m["album"] = m["album"].strip()
    try:
        known = json.load(open(os.path.join(DATA, "albums-index.json")))
    except Exception:
        known = {}
    k = f"{primary(m['album_artist'])}|{norm(m['album'])}"
    if k in known:
        m.update(known[k])
    else:
        known[k] = {x: m[x] for x in ("album", "album_artist", "date")}
        try:
            tmp = os.path.join(DATA, ".albums-index.tmp")
            json.dump(known, open(tmp, "w"), ensure_ascii=False)
            os.replace(tmp, os.path.join(DATA, "albums-index.json"))
        except OSError:
            pass
    return m


def run(*a):
    return subprocess.run(a, capture_output=True, stdin=subprocess.DEVNULL)


def audio_md5(p):
    r = run("ffmpeg", "-v", "error", "-i", p, "-map", "0:a", "-c", "copy", "-f", "md5", "-")
    return r.stdout if r.returncode == 0 else b""


def tag(path, artist="", title=""):
    info = json.loads(run("ffprobe", "-v", "quiet", "-of", "json", "-show_format", path).stdout or b"{}").get("format", {})
    old = {k.lower(): v for k, v in info.get("tags", {}).items()}
    artist, title = artist or old.get("artist", ""), title or old.get("title", "")
    if not artist or not title:
        return 2
    duration = round(float(info.get("duration") or 0))
    m = lookup(artist, title, duration, old.get("album", ""))
    ext = os.path.splitext(path)[1].lower()
    fmt = {".flac": "flac", ".mp3": "mp3", ".m4a": "ipod"}.get(ext)
    if not m or not fmt:
        return 2
    keep = {k: v for k, v in old.items() if k.startswith("replaygain") or k in ("genre", "composer", "lyrics")}
    tags = {**keep, **{k: str(m[k]) for k in ("artist", "title", "album", "album_artist", "date", "track", "disc") if m[k] != ""}}
    tmp = os.path.join(os.path.dirname(path), f".{hashlib.md5(path.encode()).hexdigest()[:10]}.part")
    with tempfile.TemporaryDirectory() as td:
        cover = os.path.join(td, "c.jpg")
        try:
            data = urllib.request.urlopen(urllib.request.Request(m["cover"], headers={"User-Agent": os.environ.get("APP_USER_AGENT", "serveur-musique/1.0")}), timeout=15).read()
            open(cover, "wb").write(data)
        except Exception:
            cover = ""
        cmd = ["ffmpeg", "-v", "error", "-y", "-i", path] + (["-i", cover, "-map", "0:a", "-map", "1:v"] if cover else ["-map", "0"])
        cmd += ["-c", "copy", "-map_metadata", "-1"] + (["-disposition:v:0", "attached_pic"] if cover else [])
        for k, v in tags.items():
            cmd += ["-metadata", f"{k}={v}"]
        r = run(*cmd, "-f", fmt, tmp)
    try:
        before = audio_md5(path)
        if r.returncode != 0 or not before or before != audio_md5(tmp):
            print((r.stderr or b"audio different")[-300:], file=sys.stderr)
            return 1
        os.chmod(tmp, 0o644)
        os.replace(tmp, path)
    finally:
        if os.path.exists(tmp):
            os.unlink(tmp)
    print(json.dumps(m, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    a = sys.argv[1:]
    if len(a) == 3 and a[0] == "lookup":
        r = lookup(a[1], a[2])
        print(json.dumps(r, ensure_ascii=False))
        sys.exit(0 if r else 2)
    if len(a) in (2, 4) and a[0] == "tag":
        sys.exit(tag(*a[1:]))
    sys.exit(__doc__)

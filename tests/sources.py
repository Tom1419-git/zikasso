#!/usr/bin/env python3
"""Essai des sources avec de faux slskd, Prowlarr et qBittorrent, sur une installation NEUVE.

    python3 tests/sources.py http://127.0.0.1:4534 DOSSIER_TELECHARGEMENTS

DOSSIER_TELECHARGEMENTS contient `soulseek/` et `torrents/`, vus aussi par le serveur testé.
"""
import json, os, pathlib, sys, threading, time, urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import client
from client import Client, check
from son import flac

BASE, DL = sys.argv[1], pathlib.Path(sys.argv[2])
KEY, PASS = "CLE-TRES-SECRETE-1234", "MOT-DE-PASSE-SECRET-5678"
magnet = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=x"
torrents, transfers, seen = [], [], {"urls": 0, "files": 0}
(DL / "torrents").mkdir(parents=True, exist_ok=True); (DL / "soulseek").mkdir(parents=True, exist_ok=True)


class Fake(BaseHTTPRequestHandler):
    def log_message(self, *a): pass

    def out(self, code, body=b"", **h):
        body = body if isinstance(body, bytes) else json.dumps(body).encode()
        self.send_response(code)
        for k, v in {"Content-Length": str(len(body)), **{k.replace("_", "-"): v for k, v in h.items()}}.items(): self.send_header(k, v)
        self.end_headers(); self.wfile.write(body)

    def body(self): return self.rfile.read(int(self.headers.get("Content-Length") or 0))


class Prowlarr(Fake):
    def do_GET(self):
        u = urllib.parse.urlparse(self.path); q = dict(urllib.parse.parse_qsl(u.query))
        if self.headers.get("X-Api-Key") != KEY: return self.out(401)
        if u.path.endswith("system/status"): return self.out(200, {"appName": "Prowlarr"})
        if u.path.endswith("indexer"): return self.out(200, [{"enable": True}, {"enable": False}])
        me = f"http://127.0.0.1:{self.server.server_port}"
        if u.path == "/dl/1": return self.out(301, Location=magnet)
        if u.path == "/dl/2": return self.out(200, b"d8:announce3:abce")
        if "rien" in q["query"].lower() or "Soulseek" in q["query"]: return self.out(200, [])
        self.out(200, [{"title": "Artiste Torrent - Album FLAC", "indexer": "Essai", "seeders": 5, "size": 9000000, "protocol": "torrent", "downloadUrl": f"{me}/dl/1?apikey={KEY}"},
                       {"title": "Artiste Torrent - Autre MP3", "indexer": "Essai", "seeders": 8, "size": 5000000, "protocol": "torrent", "downloadUrl": f"{me}/dl/2?apikey={KEY}"},
                       {"title": "Piege FLAC", "indexer": "Essai", "seeders": 1, "size": 5000000, "protocol": "torrent", "downloadUrl": "http://127.0.0.1:1/vol"}])


class Qbit(Fake):
    def do_POST(self):
        b = self.body()
        if self.path.endswith("auth/login"):
            f = dict(urllib.parse.parse_qsl(b.decode()))
            return self.out(200, b"Ok.", Set_Cookie="SID=abc; HttpOnly; path=/") if f == {"username": "admin", "password": PASS} else self.out(200, b"Fails.")
        if self.headers.get("Cookie") != "SID=abc": return self.out(403)
        parts = {p.split(b'name="')[1].split(b'"')[0].decode(): p.split(b"\r\n\r\n", 1)[1].rsplit(b"\r\n", 1)[0] for p in b.split(b"--" + b.split(b"\r\n")[0][2:]) if b'name="' in p}
        seen["files" if "torrents" in parts else "urls"] += 1
        n = len(torrents) + 1
        d = DL / "torrents" / f"Album {n}" / "CD1"; d.mkdir(parents=True)
        (d / f"0{n}.flac").write_bytes(flac(f"Titre torrent {n}", "Artiste Torrent", f"Album {n}", notes=(200 + 50 * n, 300)))
        torrents.append({"tags": parts["tags"].decode(), "category": parts["category"].decode(), "progress": 0.4, "state": "downloading", "content_path": parts["savepath"].decode() + f"/Album {n}", "at": time.time()})
        self.out(200, b"Ok.")

    def do_GET(self):
        if self.headers.get("Cookie") != "SID=abc": return self.out(403)
        if self.path.endswith("version"): return self.out(200, b"v5.1.0")
        for t in torrents:
            if time.time() - t["at"] > 8: t.update(progress=1, state="uploading")
        self.out(200, torrents)


class Slskd(Fake):
    def ok(self): return self.headers.get("X-API-Key") == KEY

    def do_DELETE(self): self.out(204)

    def do_POST(self):
        b = json.loads(self.body())
        if not self.ok(): return self.out(401)
        if self.path.endswith("searches"): self.server.q = b["searchText"]; return self.out(200, {"id": "r1"})
        f = b[0]["filename"]
        (DL / "soulseek" / "Album S").mkdir(exist_ok=True)
        (DL / "soulseek" / "Album S" / f.split("\\")[-1]).write_bytes(flac("Titre S", "Artiste Soulseek", "Album S", notes=(500, 600)))
        transfers.append(f); self.out(201, {})

    def do_GET(self):
        if not self.ok(): return self.out(401)
        if self.path.endswith("server"): return self.out(200, {"isLoggedIn": True})
        if "responses" in self.path:
            hit = "soulseek" in self.server.q.lower()
            return self.out(200, [{"username": "pair", "hasFreeUploadSlot": True, "files": [{"filename": "a\\Artiste Soulseek\\Album S\\01 - Titre S.flac", "size": 9000000, "bitDepth": 16}]}] if hit else [])
        self.out(200, [{"username": "pair", "directories": [{"files": [{"filename": f, "state": "Completed, Succeeded", "percentComplete": 100} for f in transfers]}]}])


def serve(h):
    s = ThreadingHTTPServer(("127.0.0.1", 0), h); threading.Thread(target=s.serve_forever, daemon=True).start()
    return f"http://127.0.0.1:{s.server_port}"


P, Q, S = serve(Prowlarr), serve(Qbit), serve(Slskd)
a, m = Client(BASE), Client(BASE)
for _ in range(60):
    try:
        if a.raw("GET", "/healthz")[0] == 200: break
    except OSError: pass
    time.sleep(0.5)
pw = "mot de passe de test"
a.json("POST", "/api/auth/setup", {"username": "alice", "password": pw, "code": os.environ["CODE"]}); a.json("POST", "/api/admin/accounts", {"username": "bob", "password": pw}); m.json("POST", "/api/auth/login", {"username": "bob", "password": pw})
SRC = "/api/admin/sources"
check("page Sources refusée aux membres", all(m.json(*x)[0] == 403 for x in [("GET", SRC), ("POST", SRC, {}), ("POST", SRC + "/test", {"service": "slskd", "change": {}})]))
check("tout est éteint au départ", not any(a.json("GET", "/api/me")[1]["features"][k] for k in ("downloads", "soulseek", "torrents", "podcasts")))
check("recherche de torrents absente", a.json("POST", "/api/torrents/download", {"id": "x"})[0] == 404)


def test(service, **c): return a.json("POST", SRC + "/test", {"service": service, "change": c})[1]
def save(service, **c): return a.json("POST", SRC, {"service": service, "change": {"enabled": True, **c}})


for label, r, word in [("mauvaise clé", test("prowlarr", url=P, key="faux"), "refuse"), ("port fermé", test("prowlarr", url="http://127.0.0.1:1", key=KEY), "refusée"),
                       ("mauvais service", test("prowlarr", url=Q, key=KEY), "refuse"), ("nom inconnu", test("slskd", url="http://nexiste.invalid:5030", key=KEY), "introuvable"),
                       ("mauvais mot de passe", test("qbittorrent", url=Q, user="admin", password="faux"), "refuse"), ("clé absente", test("prowlarr", url=P), "clé")]:
    check(f"erreur claire : {label}", not r["ok"] and word in r["message"], r)
r = test("prowlarr", url=P, key=KEY); check("Prowlarr joint", r["ok"] and "1 indexeur actif" in r["message"], r)
r = test("qbittorrent", url=Q, user="admin", password=PASS); check("qBittorrent joint", r["ok"] and "Attention" not in r["message"], r)
r = test("slskd", url=S, key=KEY); check("slskd joint", r["ok"] and "Attention" not in r["message"], r)
check("un test n'enregistre rien", not a.json("GET", SRC)[1]["prowlarr"]["url"])
check("Prowlarr enregistré", save("prowlarr", url=P, key=KEY)[1]["features"]["torrents"] is False)
check("torrents activés avec qBittorrent", save("qbittorrent", url=Q, user="admin", password=PASS)[1]["features"]["torrents"])
check("secret gardé si le champ est vide", save("prowlarr", url=P, key="")[0] == 200 and test("prowlarr", url=P)["ok"])
check("secret jamais envoyé à une nouvelle adresse", save("prowlarr", url="http://127.0.0.1:9")[0] == 400 and not test("prowlarr", url="http://127.0.0.1:9")["ok"])
seen_by_browser = [a.raw("GET", SRC)[2]]


def queue(): return a.json("GET", "/api/queue")[1]
def wait_song(title, seconds=60):
    for _ in range(seconds * 2):
        d = a.json("GET", "/api/songs?q=" + urllib.parse.quote(title))[1]
        if any(x["title"] == title for x in d.get("song") or []): return True
        time.sleep(0.5)
    return False


r = m.raw("POST", "/api/sources/search", json.dumps({"query": "Artiste Torrent"}).encode(), {"Content-Type": "application/json"})
seen_by_browser.append(r[2]); found = json.loads(r[2])
check("recherche : sans perte d'abord, Soulseek éteint", [t["title"][-4:] for t in found["torrents"]] [:1] == ["FLAC"] and found["soulseek"] is None, found)
bad = [t for t in found["torrents"] if t["title"].startswith("Piege")][0]
check("lien vers une autre adresse refusé", m.json("POST", "/api/torrents/download", {"id": bad["id"]})[0] == 502)
check("torrent par fichier", m.json("POST", "/api/torrents/download", {"id": [t for t in found["torrents"] if "MP3" in t["title"]][0]["id"]})[0] == 200 and seen["files"] == 1)
a.json("POST", "/api/catalog/queue-tracks", {"tracks": [{"artist": "Artiste Torrent", "title": "Titre torrent 2"}]})
save("slskd", url=S, key=KEY)
check("ordre changé", a.json("POST", SRC, {"order": ["torrents", "soulseek", "extra"]})[0] == 200 and a.json("POST", SRC, {"order": ["torrents"]})[0] == 400)
a.json("POST", "/api/catalog/queue-tracks", {"tracks": [{"artist": "Artiste Soulseek", "title": "Titre S"}]})
check("torrent choisi à la main importé", wait_song("Titre torrent 1"), queue())
check("titre demandé trouvé par torrent (magnet)", wait_song("Titre torrent 2") and seen["urls"] == 1, queue())
check("titre demandé trouvé sur Soulseek", wait_song("Titre S"), queue())
for _ in range(40):
    q = queue(); text = json.dumps(q)
    if text.count('"done"') >= 3: break
    time.sleep(0.5)
check("les trois demandes sont terminées", text.count('"done"') >= 3, text)
check("fichiers du torrent laissés en place", (DL / "torrents/Album 1/CD1/01.flac").exists())
seen_by_browser += [a.raw("GET", x)[2] for x in ("/api/queue", "/api/admin/overview", "/api/me", SRC)]
check("aucun secret envoyé au navigateur", not any(k.encode() in b for b in seen_by_browser for k in (KEY, PASS)))
check("réglages effacés", a.json("POST", SRC, {"service": "prowlarr", "change": {"forget": True}})[1]["features"]["torrents"] is False and not a.json("GET", SRC)[1]["prowlarr"]["hasKey"])
if os.environ.get("JOURNAL"):
    t = open(os.environ["JOURNAL"]).read(); check("aucun secret dans le journal", KEY not in t and PASS not in t)
    check("réglages lisibles par le serveur seul", os.stat(os.environ["REGLAGES"]).st_mode & 0o077 == 0)
print(f"\n{client.count} contrôles réussis")

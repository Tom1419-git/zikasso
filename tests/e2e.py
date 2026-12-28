#!/usr/bin/env python3
"""Essai complet sur une installation NEUVE (elle doit être vide, elle sera modifiée).

    CODE=XXXX-XXXX-XXXX python3 tests/e2e.py http://127.0.0.1:4534

CODE est le code d'installation affiché dans le journal du serveur.
"""
import os, sys, time, urllib.parse
import client
from client import Client, check
from son import flac

BASE = sys.argv[1]
PASS = "mot de passe de test"
CODE = os.environ["CODE"]


def wait(label, job, seconds=60):
    end = time.time() + seconds
    while time.time() < end:
        try:
            r = job()
            if r:
                return r
        except OSError:
            pass
        time.sleep(0.5)
    raise SystemExit(f"ECHEC  {label} : rien au bout de {seconds} s")


def upload(c, name, data):
    return c.raw("POST", "/api/upload", data, {"X-App-Upload": "1", "X-Filename": urllib.parse.quote(name), "Content-Type": "application/octet-stream"})


admin, bob, axb, nobody = Client(BASE), Client(BASE), Client(BASE), Client(BASE)
wait("démarrage", lambda: nobody.raw("GET", "/healthz")[0] == 200)
s = nobody.json("GET", "/api/auth/status")[1]
check("installation neuve, compte à créer", s["setup"] and not s["connected"], s)

for path in ["/api/me", "/api/songs", "/api/playlists", "/api/stream/x", "/api/admin/accounts", "/api/queue"]:
    check(f"refusé sans connexion : {path}", nobody.raw("GET", path)[0] == 401)
check("en-tête d'identité forgé ignoré", nobody.raw("GET", "/api/me", None, {"Remote-User": "app-service", "Remote-Groups": "app-admin"})[0] == 401)
first = {"username": "eve", "password": PASS}
check("premier compte refusé sans le code du journal", nobody.json("POST", "/api/auth/setup", first)[0] == 403)
check("premier compte refusé avec un faux code", nobody.json("POST", "/api/auth/setup", {**first, "code": "AAAA-AAAA-AAAA"})[0] == 403)
check("mot de passe trop court refusé", nobody.json("POST", "/api/auth/setup", {"username": "alice", "password": "court", "code": CODE})[0] == 400)
check("nom réservé refusé", nobody.json("POST", "/api/auth/setup", {"username": "app-service", "password": PASS, "code": CODE})[0] == 409)
code, r = admin.json("POST", "/api/auth/setup", {"username": "Alice", "password": PASS, "code": CODE.lower()})
check("création du premier compte", code == 200, r)
check("deuxième installation refusée", nobody.json("POST", "/api/auth/setup", {**first, "code": CODE})[0] == 409)
code, me = admin.json("GET", "/api/me")
check("administrateur connecté", code == 200 and me["username"] == "alice" and me["isAdmin"], me)
check("téléchargements et podcasts éteints par défaut", not me["features"]["downloads"] and not me["features"]["podcasts"], me)
check("route Soulseek absente", admin.json("POST", "/api/slskd/search", {"query": "x"})[0] == 404)

for page, kind in [("/", "html"), ("/login", "html"), ("/ui.js", "javascript"), ("/ui.css", "css"), ("/offline.js", "javascript"), ("/sw.js", "javascript"), ("/logo.png", "png"), ("/manifest.json", "json")]:
    code, h, _ = nobody.raw("GET", page)
    check(f"page {page}", code == 200 and kind in h["content-type"], (code, h["content-type"]))

for name in ["a_b", "axb"]:
    check(f"compte {name} créé", admin.json("POST", "/api/admin/accounts", {"username": name, "password": PASS})[0] == 200)
check("mauvais mot de passe refusé", bob.json("POST", "/api/auth/login", {"username": "a_b", "password": "faux faux"})[0] == 401)
check("connexion locale", bob.json("POST", "/api/auth/login", {"username": "a_b", "password": PASS})[0] == 200)
check("connexion locale, second membre", axb.json("POST", "/api/auth/login", {"username": "axb", "password": PASS})[0] == 200)
check("un membre n'est pas administrateur", bob.json("GET", "/api/me")[1]["isAdmin"] is False)
for method, path in [("GET", "/api/admin/accounts"), ("GET", "/api/admin/overview"), ("POST", "/api/admin/scan"), ("DELETE", "/api/admin/accounts/alice")]:
    check(f"refusé à un membre : {method} {path}", bob.raw(method, path)[0] == 403)
check("requête venue d'un autre site refusée", admin.raw("POST", "/api/admin/scan", b"", {"Origin": "https://ailleurs.example"})[0] == 403)

song = flac("Premier essai", "Artiste Test")
code, _, out = upload(bob, "essai.flac", song)
check("envoi d'un morceau", code == 200, out)
check("faux fichier audio refusé", upload(bob, "faux.flac", b"<?php echo 1; ?>" * 10)[0] >= 400)
check("nom de fichier dangereux refusé", upload(bob, "../x.flac", song)[0] == 400)


def find(c):
    d = c.json("GET", "/api/songs?q=" + urllib.parse.quote("Premier essai"))[1]
    return next((x for x in (d.get("song") or []) if x["title"] == "Premier essai"), None)


track = wait("indexation du morceau", lambda: find(admin), 30)
check("morceau dans la bibliothèque", track["artist"] == "Artiste Test", track)
url = "/api/stream/" + track["id"]
code, h, out = admin.raw("GET", url)
check("lecture du morceau, octet pour octet", code == 200 and out == song, (code, len(out), h["content-type"]))
code, h, out = admin.raw("GET", url, None, {"Range": "bytes=100-199"})
check("avance rapide (lecture partielle)", code == 206 and out == song[100:200], (code, len(out)))
check("lecture refusée sans connexion", nobody.raw("GET", url)[0] == 401)
check("pochette servie", admin.raw("GET", "/api/art/" + str(track.get("coverArt") or track["id"]))[0] == 200)

code, r = bob.json("POST", "/api/playlists/create", {"name": "Liste de a_b", "song_ids": [track["id"]]})
check("playlist créée", code == 200, r)


def lists(c):
    d = c.json("GET", "/api/playlists")[1]
    return {p["name"]: p["id"] for p in (d if isinstance(d, list) else d.get("playlists", []))}


mine = lists(bob)
check("playlist visible par son auteur", "Liste de a_b" in mine, mine)
check("playlist invisible pour les autres", "Liste de a_b" not in lists(admin) and "Liste de a_b" not in lists(axb))
check("playlist d'un autre illisible", axb.json("GET", "/api/playlist/" + mine["Liste de a_b"])[0] >= 400)
fav = lambda c: c.json("GET", "/api/playlist/favoris")[1]
check("favoris vides au départ", fav(bob)["favorites"] and fav(bob)["entry"] == [], fav(bob))
check("ajout aux favoris", bob.json("POST", "/api/favorites", {"id": track["id"], "on": True})[0] == 200 and [e["id"] for e in fav(bob)["entry"]] == [track["id"]])
check("favoris en tête des playlists", bob.json("GET", "/api/playlists")[1]["playlists"][0]["songCount"] == 1 and bob.json("GET", "/api/home")[1]["favorites"] == [track["id"]])
check("favoris propres à chaque compte", fav(axb)["entry"] == [] and fav(admin)["entry"] == [])
check("favoris impossibles à supprimer", bob.json("POST", "/api/playlists/favoris/delete")[0] >= 400 and len(fav(bob)["entry"]) == 1)
check("retrait des favoris", bob.json("POST", "/api/favorites", {"id": track["id"], "on": False})[0] == 200 and fav(bob)["entry"] == [])
check("ajout par la liste des playlists", bob.json("POST", "/api/playlists/favoris/add", {"song_ids": [track["id"]]})[0] == 200 and len(fav(bob)["entry"]) == 1)
check("favoris refusés sans connexion", nobody.json("POST", "/api/favorites", {"id": track["id"], "on": True})[0] == 401)
check("lecture enregistrée", bob.json("POST", "/api/play-event", {"id": track["id"], "title": "Premier essai", "artist": "Artiste Test", "duration": 6})[0] == 200)
check("statistiques personnelles", bob.json("GET", "/api/profile")[1]["total_plays"] == 1 and axb.json("GET", "/api/profile")[1]["total_plays"] == 0)
o = admin.json("GET", "/api/admin/overview")[1]
check("état des services", o["services"]["navidrome"] and o["services"]["slskd"] is None, o["services"])

check("dernier administrateur protégé", admin.json("DELETE", "/api/admin/accounts/alice")[0] == 409)
check("changement de mot de passe", bob.json("POST", "/api/auth/password", {"current": PASS, "new": PASS + "2"})[0] == 200)
again = Client(BASE)
check("ancien mot de passe refusé", again.json("POST", "/api/auth/login", {"username": "a_b", "password": PASS})[0] == 401)
check("nouveau mot de passe accepté", again.json("POST", "/api/auth/login", {"username": "a_b", "password": PASS + "2"})[0] == 200)
code, r = admin.json("DELETE", "/api/admin/accounts/a_b")
check("suppression d'un compte", code == 200, r)
check("session du compte supprimé fermée", bob.raw("GET", "/api/me")[0] == 401)
check("nom voisin intact", axb.json("GET", "/api/me")[0] == 200 and axb.json("GET", "/api/playlists")[0] == 200)
admin.json("POST", "/api/admin/accounts", {"username": "a_b", "password": PASS})
check("nouveau compte du même nom", again.json("POST", "/api/auth/login", {"username": "a_b", "password": PASS})[0] == 200)
check("rien hérité de l'ancien compte", fav(again)["entry"] == [] and "Liste de a_b" not in lists(again) and again.json("GET", "/api/profile")[1]["total_plays"] == 0)
codes = [nobody.json("POST", "/api/auth/login", {"username": "alice", "password": "faux faux"})[0] for _ in range(11)]
check("essais répétés bloqués", codes[-1] == 429 and codes[0] == 401, codes)
check("déconnexion", admin.json("POST", "/api/auth/logout")[0] == 200 and admin.raw("GET", "/api/me")[0] == 401)
print(f"\n{client.count} contrôles réussis")

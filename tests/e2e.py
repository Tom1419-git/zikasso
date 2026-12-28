#!/usr/bin/env python3
"""Essai complet sur une installation NEUVE (elle doit être vide, elle sera modifiée).

    CODE=XXXX-XXXX-XXXX python3 tests/e2e.py http://127.0.0.1:4534

CODE est le code d'installation affiché dans le journal du serveur.
"""
import json, os, sys, time, urllib.parse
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

# Partage entre comptes : rien sans accord, écoute seule ou modification au choix du propriétaire.
check("envoi d'un second morceau", upload(bob, "second.flac", flac("Second essai", "Artiste Test"))[0] == 200)
other = wait("indexation du second morceau", lambda: next((x for x in admin.json("GET", "/api/library/songs")[1]["songs"] if x["title"] == "Second essai"), None), 30)
pid = mine["Liste de a_b"]
opened = lambda c: c.json("GET", "/api/playlist/" + pid)
titles = lambda c: [e["title"] for e in opened(c)[1].get("entry", [])]
share = lambda c, user, access: c.json("POST", f"/api/playlists/{pid}/share", {"user": user, "access": access})[0]
add = lambda c, song: c.json("POST", f"/api/playlists/{pid}/add", {"song_ids": [song["id"]]})[0]
check("partage impossible par un autre", share(axb, "axb", "write") >= 400 and share(admin, "alice", "write") >= 400 and opened(axb)[0] >= 400)
check("partage vers un compte inconnu refusé", share(bob, "personne", "read") == 400)
check("partage en écoute seule", share(bob, "axb", "read") == 200 and "Liste de a_b" in lists(axb) and "Liste de a_b" not in lists(admin))
d = opened(axb)[1]
check("propriétaire et droit annoncés", d["sharedBy"] == "a_b" and d["canEdit"] is False and len(d["entry"]) == 1, d)
check("écoute seule : ajout refusé", add(axb, other) == 403)
check("écoute seule : retrait et changement refusés", axb.json("POST", f"/api/playlists/{pid}/remove", {"index": 0})[0] == 403 and axb.json("POST", f"/api/playlists/{pid}/update", {"name": "x", "song_ids": []})[0] == 403)
check("écoute seule : pas de partage à son tour", share(axb, "alice", "read") == 403 and axb.json("POST", "/api/links", {"kind": "playlist", "id": pid, "days": 7})[0] == 403)
check("droit de modifier", share(bob, "axb", "write") == 200 and add(axb, other) == 200 and titles(bob) == ["Premier essai", "Second essai"], titles(bob))
seen = opened(bob)[1]["changed"]
order = lambda c, v, songs: c.json("POST", f"/api/playlists/{pid}/update", {"name": "Liste de a_b", "song_ids": [x["id"] for x in songs], "seen": v})
code, r = order(axb, seen, [other, track])
check("ordre changé par la personne invitée", code == 200 and titles(bob) == ["Second essai", "Premier essai"], r)
check("version dépassée refusée", order(bob, seen, [track])[0] == 409 and len(titles(bob)) == 2)
check("version suivante acceptée", order(bob, r["changed"], [track, other])[0] == 200)
check("retrait d'un titre déplacé refusé", bob.json("POST", f"/api/playlists/{pid}/remove", {"index": 0, "song_id": other["id"]})[0] == 409)
check("retrait d'un titre", axb.json("POST", f"/api/playlists/{pid}/remove", {"index": 1, "song_id": other["id"]})[0] == 200 and titles(bob) == ["Premier essai"])
check("quitter ne supprime rien", axb.json("POST", f"/api/playlists/{pid}/delete")[0] == 200 and opened(axb)[0] >= 400 and titles(bob) == ["Premier essai"])
share(bob, "axb", "read")
check("accès retiré", share(bob, "axb", "none") == 200 and opened(axb)[0] >= 400 and "Liste de a_b" not in lists(axb))

# Liens : ouverts aux comptes, puis sans compte seulement si l'administrateur le permet.
link = lambda c, **k: c.json("POST", "/api/links", {"kind": "playlist", "id": pid, "days": 7, **k})
check("durée du lien contrôlée", link(bob, days=0)[0] == 400 and link(bob, days=366)[0] == 400)
check("lien sans compte refusé par défaut", link(bob, guest=True)[0] == 403)
tok = link(bob)[1]["token"]
code, d = axb.json("GET", "/api/shared/" + tok)
check("lien ouvert par un autre compte", code == 200 and d["by"] == "a_b" and [x["title"] for x in d["songs"]] == ["Premier essai"], d)
check("lien refusé sans connexion", nobody.json("GET", "/api/shared/" + tok)[0] == 401 and nobody.json("GET", "/api/guest/" + tok)[0] == 404)
code, d = axb.json("POST", f"/api/shared/{tok}/keep")
check("ajout au profil en une fois", code == 200 and lists(axb).get("Liste de a_b") == d["id"] != pid, d)
album = axb.json("POST", "/api/links", {"kind": "album", "title": "Album", "artist": "Artiste Test", "songs": [other["id"]], "days": 1})[1]["token"]
check("lien d'un album", [x["title"] for x in bob.json("GET", "/api/shared/" + album)[1]["songs"]] == ["Second essai"])
check("option réservée à l'administrateur", bob.json("POST", "/api/admin/guests", {"on": True})[0] == 403 and admin.json("POST", "/api/admin/guests", {"on": True})[0] == 200)
check("ancien lien toujours réservé aux comptes", nobody.json("GET", "/api/guest/" + tok)[0] == 404)
free = link(bob, guest=True)[1]["token"]
code, d = nobody.json("GET", "/api/guest/" + free)
check("contenu ouvert sans compte", code == 200 and len(d["songs"]) == 1 and "a_b" not in json.dumps({k: v for k, v in d.items() if k != "title"}) and "path" not in d["songs"][0], d)
code, h, out = nobody.raw("GET", f"/api/guest/{free}/stream/{track['id']}")
check("écoute sans compte", code == 200 and out == song and "noindex" in h["x-robots-tag"], (code, len(out)))
check("rien d'autre sans compte", all(nobody.raw("GET", x)[0] in (401, 404) for x in (f"/api/guest/{free}/stream/{other['id']}", f"/api/guest/{free}/art/{other['id']}", "/api/stream/" + track["id"], "/api/library/songs", f"/api/guest/{tok}/stream/{track['id']}")))
check("page d'écoute", nobody.raw("GET", "/p/" + free)[0] == 200)
admin.json("POST", "/api/admin/guests", {"on": False})
check("option éteinte : effet immédiat", nobody.json("GET", "/api/guest/" + free)[0] == 404 and nobody.raw("GET", f"/api/guest/{free}/stream/{track['id']}")[0] == 404)
check("liens visibles par leur auteur seulement", len(bob.json("GET", "/api/links")[1]["links"]) == 2 and len(axb.json("GET", "/api/links")[1]["links"]) == 1)
check("fermeture par un autre refusée", axb.raw("DELETE", "/api/links/" + tok)[0] == 404 and bob.json("GET", "/api/shared/" + tok)[0] == 200)
check("lien fermé", bob.json("DELETE", "/api/links/" + tok)[0] == 200 and axb.json("GET", "/api/shared/" + tok)[0] == 404)
share(bob, "axb", "read")
r = bob.json("POST", "/api/radio", {"id": track["id"]})[1]["songs"]
check("radio tirée de la bibliothèque, sans le titre de départ", [x["id"] for x in r] == [other["id"]], r)
check("radio : titre inconnu ou personne non connectée", bob.json("POST", "/api/radio", {"id": "rien"})[0] == 404 and nobody.json("POST", "/api/radio", {"id": track["id"]})[0] == 401)
check("lecture enregistrée", bob.json("POST", "/api/play-event", {"id": track["id"], "title": "Premier essai", "artist": "Artiste Test", "duration": 6})[0] == 200)
check("statistiques personnelles", bob.json("GET", "/api/profile")[1]["total_plays"] == 1 and axb.json("GET", "/api/profile")[1]["total_plays"] == 0)
heard = lambda c, sec: c.json("POST", "/api/heard", {"id": track["id"], "title": "Premier essai", "artist": "Artiste Test", "duration": 60, "seconds": sec, "offset": 60})[0]
check("temps écouté enregistré", heard(bob, 45) == 200 and heard(bob, 5) == 200 and heard(bob, 90_000) == 400 and heard(nobody, 45) == 401)
y = bob.json("GET", "/api/recap")[1]
check("récapitulatif de l'année", y["plays"] == 1 and y["seconds"] == 50 and y["tracks"][0]["title"] == "Premier essai" and sum(y["months"]) == 50, y)
check("récapitulatif propre à chaque compte", axb.json("GET", "/api/recap")[1]["plays"] == 0 and admin.json("GET", "/api/recap")[1]["plays"] == 0)
o = admin.json("GET", "/api/admin/overview")[1]
check("l'administrateur ne voit que des totaux", set(o["users"]["a_b"]) == {"total_plays", "total_seconds"}, o["users"])
check("état des services", o["services"]["navidrome"] and o["services"]["slskd"] is None, o["services"])

# Langue : navigateur, puis choix du compte, y compris pour les messages du serveur.
page = lambda c, path, lang="": c.raw("GET", path, None, {"Accept-Language": lang} if lang else {})[2].decode()
check("page de connexion en français ou en anglais", "Se connecter" in page(nobody, "/login", "fr-CH,fr") and "Sign in" in page(nobody, "/login", "en-GB,en;q=0.9") and "Sign in" in page(nobody, "/login", "de"))
code, _, out = nobody.raw("POST", "/api/auth/login", json.dumps({"username": "personne", "password": "faux faux"}).encode(), {"Content-Type": "application/json", "Accept-Language": "en"})
check("erreur du serveur en anglais", code == 401 and json.loads(out)["error"] == "Wrong name or password.", out)
check("langue choisie pour le compte", bob.json("POST", "/api/language", {"lang": "en"})[0] == 200 and bob.json("GET", "/api/me")[1]["language"] == "en" and bob.json("GET", "/api/playlists")[1]["playlists"][0]["name"] == "Favourites")
other_device = Client(BASE)
other_device.json("POST", "/api/auth/login", {"username": "a_b", "password": PASS})
check("même langue sur un autre appareil", "Add to a playlist" in page(other_device, "/", "fr") and "Ajouter à une playlist" in page(axb, "/", "fr"))
check("retour à la langue du navigateur", bob.json("POST", "/api/language", {"lang": "auto"})[0] == 200 and "Ajouter à une playlist" in page(bob, "/", "fr") and bob.json("POST", "/api/language", {"lang": "xx"})[0] == 400)
check("dernier administrateur protégé", admin.json("DELETE", "/api/admin/accounts/alice")[0] == 409)
check("changement de mot de passe", bob.json("POST", "/api/auth/password", {"current": PASS, "new": PASS + "2"})[0] == 200)
again = Client(BASE)
check("ancien mot de passe refusé", again.json("POST", "/api/auth/login", {"username": "a_b", "password": PASS})[0] == 401)
check("nouveau mot de passe accepté", again.json("POST", "/api/auth/login", {"username": "a_b", "password": PASS + "2"})[0] == 200)
code, r = admin.json("DELETE", "/api/admin/accounts/a_b")
check("suppression d'un compte", code == 200, r)
check("session du compte supprimé fermée", bob.raw("GET", "/api/me")[0] == 401)
check("partages du compte supprimé fermés", opened(axb)[0] >= 400 and axb.json("GET", "/api/shared/" + free)[0] == 404 and len(axb.json("GET", "/api/links")[1]["links"]) == 1)
check("nom voisin intact", axb.json("GET", "/api/me")[0] == 200 and axb.json("GET", "/api/playlists")[0] == 200)
admin.json("POST", "/api/admin/accounts", {"username": "a_b", "password": PASS})
check("nouveau compte du même nom", again.json("POST", "/api/auth/login", {"username": "a_b", "password": PASS})[0] == 200)
check("rien hérité de l'ancien compte", fav(again)["entry"] == [] and "Liste de a_b" not in lists(again) and again.json("GET", "/api/profile")[1]["total_plays"] == 0)
codes = [nobody.json("POST", "/api/auth/login", {"username": "alice", "password": "faux faux"})[0] for _ in range(11)]
check("essais répétés bloqués", codes[-1] == 429 and codes[0] == 401, codes)
check("déconnexion", admin.json("POST", "/api/auth/logout")[0] == 200 and admin.raw("GET", "/api/me")[0] == 401)
print(f"\n{client.count} contrôles réussis")

#!/usr/bin/env python3
"""Connexion aux vrais slskd, Prowlarr et qBittorrent du profil « sources ».

Lit les accès dans l'environnement : CODE (code d'installation), SLSKD_API_KEY, PROWLARR_KEY, QBIT_PASSWORD.
Aucun téléchargement n'est lancé.

    python3 tests/outils_reels.py http://127.0.0.1:4534
"""
import os, sys, time
import client
from client import Client, check

SRC = "/api/admin/sources"
a = Client(sys.argv[1])
check("compte administrateur", a.json("POST", "/api/auth/setup", {"username": "alice", "password": "mot de passe de test", "code": os.environ["CODE"]})[0] == 200)
tools = {
    "slskd": {"url": "http://slskd:5030", "key": os.environ["SLSKD_API_KEY"]},
    "prowlarr": {"url": "http://prowlarr:9696", "key": os.environ["PROWLARR_KEY"]},
    "qbittorrent": {"url": "http://qbittorrent:8080", "user": "admin", "password": os.environ["QBIT_PASSWORD"]},
}
for name, access in tools.items():
    for _ in range(20):
        r = a.json("POST", SRC + "/test", {"service": name, "change": access})[1]
        if r["ok"]: break
        time.sleep(3)
    print(f"       {name} : {r['message']}")
    check(f"{name} : connexion réussie", r["ok"], r)
    wrong = {k: ("0" * 32 if k in ("key", "password") else v) for k, v in access.items()}
    r = a.json("POST", SRC + "/test", {"service": name, "change": wrong})[1]
    check(f"{name} : mauvais accès refusé", not r["ok"], r)
    check(f"{name} : réglage enregistré", a.json("POST", SRC, {"service": name, "change": {**access, "enabled": True}})[0] == 200)
f = a.json("GET", "/api/me")[1]["features"]
check("Soulseek et torrents allumés", f["soulseek"] and f["torrents"], f)
code, r = a.json("POST", "/api/sources/search", {"query": "essai"})
check("recherche dans Prowlarr, sans indexeur", code == 200, (code, r))
shown = str(a.json("GET", SRC)[1])
check("aucun secret renvoyé", not any(v in shown for t in tools.values() for k, v in t.items() if k in ("key", "password")))
print(f"\n{client.count} contrôles réussis")

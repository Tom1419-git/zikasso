#!/usr/bin/env python3
"""Essai de la connexion SSO avec un vrai parcours : départ, formulaire du fournisseur, retour.

    python3 tests/oidc.py http://musique:4534 [nom mot_de_passe admin|membre|refus]...
"""
import html, re, sys, urllib.parse
import client
from client import Client, check


def sign_in(base, user, password):
    c = Client(base)
    code, h, body = c.raw("GET", "/api/auth/oidc/start")
    for _ in range(12):
        if code in (302, 303, 307):
            url = urllib.parse.urljoin(c.last if hasattr(c, "last") else base, h["location"])
            if url.startswith(base) and "/api/auth/oidc/callback" not in url:
                return c, url[len(base):]
            c.last = url
            code, h, body = c.raw("GET", url)
        else:
            text = body.decode(errors="replace")
            form = re.search(r"<form[^>]*action=\"([^\"]+)\"", text)
            if code != 200 or not form or 'type="password"' not in text:
                raise SystemExit(f"ECHEC  page inattendue du fournisseur ({code}) : {text[:300]}")
            data = urllib.parse.urlencode({"username": user, "password": password, "credentialId": ""}).encode()
            c.last = urllib.parse.urljoin(c.last, html.unescape(form[1]))
            code, h, body = c.raw("POST", c.last, data, {"Content-Type": "application/x-www-form-urlencoded"})
    raise SystemExit("ECHEC  trop de redirections")


base = sys.argv[1].rstrip("/")
s = Client(base).json("GET", "/api/auth/status")[1]
check("connexion SSO proposée", bool(s["sso"]), s)
args = sys.argv[2:]
for user, password, role in zip(args[::3], args[1::3], args[2::3]):
    c, end = sign_in(base, user, password)
    if role == "refus":
        check(f"{user} : hors du groupe autorisé, refusé", end == "/login?erreur=sso-groupe" and c.raw("GET", "/api/me")[0] == 401, end)
        continue
    code, me = c.json("GET", "/api/me")
    check(f"{user} : connecté par SSO", end == "/" and code == 200 and me["username"] == user and me["account"] == "sso", (end, code, me))
    check(f"{user} : droits venus du groupe", me["isAdmin"] == (role == "admin"), me)
    check(f"{user} : bibliothèque accessible", c.json("GET", "/api/playlists")[0] == 200)
c = Client(base)
check("retour SSO sans départ refusé", c.raw("GET", "/api/auth/oidc/callback?code=x&state=y")[1]["location"] == "/login?erreur=sso-expire")
print(f"\n{client.count} contrôles réussis")

#!/usr/bin/env python3
"""Bouton « Mettre à jour » avec un vrai Docker et un registre local. À lancer sur une machine jetable, à la racine du dépôt.

Images attendues dans localhost:5000 : zikasso:1.3.0 et zikasso-maj:1.3.0. Le reste est fabriqué ici.
"""
import json, pathlib, subprocess, sys, time
from client import Client, check

B, R = "http://127.0.0.1:4534", "localhost:5000/zikasso"


def run(*a, ok=True, **k):
    r = subprocess.run(a, capture_output=True, text=True, **k)
    if ok and r.returncode: raise SystemExit(f"{' '.join(a)}\n{r.stdout}{r.stderr}")
    return r.stdout.strip()


def variante(nom, version, repo=R, base="1.3.0", fin=""):
    run("docker", "build", "-q", "--provenance=false", "-t", f"{repo}:{nom}", "-", input=f"FROM {repo}:{base}\nLABEL org.opencontainers.image.version={version}\n{fin}")
    run("docker", "push", "-q", f"{repo}:{nom}")


def dernier(nom, repo=R): run("docker", "buildx", "imagetools", "create", "-t", f"{repo}:latest", f"{repo}:{nom}")
def signe(v): pathlib.Path(".signe").write_text(v)
def ident(service): return run("docker", "compose", "ps", "-aq", service)
def version(service="zikasso"): return run("docker", "inspect", "--format", '{{index .Config.Labels "org.opencontainers.image.version"}}', ident(service))
def image_id(): return run("docker", "inspect", "--format", "{{.Image}}", ident("zikasso"))
def sauvegardes(): return run("sudo", "sh", "-c", "ls sauvegardes").split()
def comptes(): return run("sudo", "cat", "data/app/users.json")


def attendre(quoi, f, limite=120):
    fin = time.time() + limite
    while time.time() < fin:
        try:
            r = f()
            if r: return r
        except (OSError, ValueError): pass
        time.sleep(.5)
    raise SystemExit(f"trop long : {quoi}\n" + run("docker", "compose", "logs", "--no-color", "--tail", "60", ok=False))


def resultat():
    code, v = a.json("GET", "/api/update")
    return v["job"] if code == 200 and v["job"] and v["job"]["state"] != "encours" else None


def attendre_cinq_minutes():
    # Sans attendre pour de vrai : l'heure de la dernière mise à jour est reculée, le délai lui-même reste celui du produit.
    time.sleep(1)
    run("docker", "exec", ident("mise-a-jour"), "sh", "-c", "sed 's/\"le\":[0-9]*/\"le\":1/' /etat/etat.json > /etat/.recul && chmod 644 /etat/.recul && mv -f /etat/.recul /etat/etat.json")


def cliquer():
    attendre("programme prêt", lambda: a.json("GET", "/api/update")[1]["helper"])
    if a.json("GET", "/api/update")[1]["job"]:
        check("moins de cinq minutes après : refusé", a.json("POST", "/api/update/start")[0] == 429)
        attendre_cinq_minutes()
    code, v = a.json("POST", "/api/update/start")
    check("demande acceptée, en cours", code == 200 and v["job"]["state"] == "encours", (code, v))


code = [l.split("Setup code : ")[1] for l in run("docker", "compose", "logs", "--no-color", "zikasso").splitlines() if "Setup code : " in l][-1].strip()
a = Client(B)
check("premier compte", a.json("POST", "/api/auth/setup", {"username": "alice", "password": "mot de passe de test", "code": code})[0] == 200)
check("la prise Docker n'est pas dans Zikasso", "docker.sock" not in run("docker", "inspect", ident("zikasso")))
check("sans compte : refusé", Client(B).json("POST", "/api/update/start")[0] in (401, 403))
check("depuis un autre site : refusé", a.raw("POST", "/api/update/start", b"{}", {"Origin": "https://evil.example", "Content-Type": "application/json"})[0] == 403)

variante("1.3.1", "1.3.1"); variante("1.2.9", "1.2.9"); variante("1.3.1", "1.3.1", R + "-maj")
variante("1.3.2", "1.3.2", fin='ENTRYPOINT ["sh", "-c", "echo abime > /data/users.json; exit 1"]')
variante("1.3.3", "1.3.3", fin='ENTRYPOINT ["sh", "-c", "echo abime > /data/users.json; sleep 600"]')
variante("1.3.4", "1.3.4", fin="LABEL zikasso.compose=99")
debut, donnees = image_id(), comptes()

vrai = subprocess.run(["docker", "run", "--rm", "--network", "host", "--entrypoint", "cosign", R + "-maj:1.3.0", "verify", R + ":1.3.1", "--certificate-identity", "x", "--certificate-oidc-issuer", "https://token.actions.githubusercontent.com"], capture_output=True, text=True)
check("le vrai cosign refuse une image sans signature", vrai.returncode != 0 and "signature" in vrai.stderr.lower(), vrai.stderr)

for nom, quoi, signature, raison in (("1.3.1", "signature d'une autre version", "1.3.0", "signature"), ("1.2.9", "version plus ancienne", "1.2.9", "ancienne"), ("1.3.4", "compose.yml trop ancien", "1.3.4", "compose")):
    dernier(nom); signe(signature); cliquer(); r = attendre("refus", resultat)
    check(f"refusée : {quoi}", (r["state"], r["reason"]) == ("refusee", raison) and image_id() == debut, r)
check("aucun refus n'a arrêté ni sauvegardé", sauvegardes() == [])

dernier("1.3.2"); signe("1.3.2"); cliquer(); r = attendre("retour", resultat, 240)
check("version cassée : ancienne version remise", (r["state"], r["reason"]) == ("remise", "demarrage") and image_id() == debut, r)
check("données d'avant remises, compte toujours ouvert", comptes() == donnees and a.json("GET", "/api/me")[0] == 200)
check("propriétaire des fichiers inchangé", run("stat", "-c", "%u", "data/app") == "1000")

# Comme une coupure de courant : le programme est tué pendant que la nouvelle version démarre.
dernier("1.3.3"); signe("1.3.3"); cliquer()
attendre("nouvelle version posée", lambda: version() == "1.3.3" and "abime" in comptes(), 90)
run("docker", "kill", ident("mise-a-jour")); run("docker", "kill", ident("zikasso"))
check("coupée au milieu : le journal est là", "en-cours" in sauvegardes())
run("docker", "start", ident("mise-a-jour")); r = attendre("reprise", resultat, 240)
check("au retour : ancienne version et données remises", (r["state"], r["reason"]) == ("remise", "coupure") and image_id() == debut and comptes() == donnees and "en-cours" not in sauvegardes(), r)

dernier("1.3.1"); dernier("1.3.1", R + "-maj"); signe("1.3.1"); cliquer(); r = attendre("réussite", resultat, 240)
check("réussie : nouvelle version en service", r["state"] == "reussie" and r["version"] == "1.3.1" and version() == "1.3.1", r)
check("compte, données et Navidrome en place", comptes() == donnees and a.json("GET", "/api/me")[0] == 200 and a.json("GET", "/api/home")[0] == 200)
attendre("remplacement du programme", lambda: version("mise-a-jour") == "1.3.1")
check("le programme s'est remplacé lui-même, sans réglage perdu", attendre("programme prêt", lambda: a.json("GET", "/api/update")[1]["helper"]))
cliquer(); r = attendre("refus", resultat)
check("déjà à jour", r["reason"] == "ajour", r)

run("docker", "compose", "up", "-d")
check("« docker compose up -d » garde la même version", version() == "1.3.1" and version("mise-a-jour") == "1.3.1")

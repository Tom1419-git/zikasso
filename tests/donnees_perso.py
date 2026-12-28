#!/usr/bin/env python3
"""Cherche des données personnelles dans les fichiers suivis et dans TOUT l'historique git.

Les règles sont générales : aucun vrai nom n'est écrit ici, sinon ce fichier le publierait.
Les clés et mots de passe sont cherchés à part, par gitleaks (voir la CI).
"""
import re, subprocess, sys

OK_MAIL = re.compile(r"@(users\.noreply\.github\.com|([\w-]+\.)*example\.(org|com|net))$", re.I)
# Adresses générales citées par les tests du filtre réseau : elles ne désignent personne.
OK_IP = {"127.0.0.1", "0.0.0.0", "100.64.0.1", "169.254.169.254", "192.168.1.1", "198.18.0.1"}
RULES = [
    ("adresse e-mail", re.compile(r"[\w.+-]+@[\w-]+(?:\.[\w-]+)*\.[a-z]{2,}\b", re.I), lambda m: OK_MAIL.search(m)),
    ("adresse IP", re.compile(r"(?<![\d.])(?:\d{1,3}\.){3}\d{1,3}(?![\d.])"),
        lambda m: any(int(x) > 255 for x in m.split(".")) or m in OK_IP or m.startswith(("192.0.2.", "198.51.100.", "203.0.113."))),
    ("dossier personnel", re.compile(r"/(?:home|Users)/[A-Za-z][\w.-]*"), lambda m: False),
    ("clé privée", re.compile(r"-----BEGIN [A-Z ]*PRIVATE KEY"), lambda m: False),
    ("signature d'outil", re.compile(r"^(?:co-authored-by|generated with)\b.*", re.I | re.M), lambda m: False),
]
SKIP = re.compile(r"(^|/)Cargo\.lock$|\.(png|woff2|jpg|webp)$")


def git(*a):
    return subprocess.run(["git", *a], check=True, capture_output=True).stdout


found = set()


def scan(where, text):
    for name, rx, allowed in RULES:
        for m in rx.findall(text):
            if not allowed(m):
                # La valeur n'est jamais affichée : les journaux de la CI seront publics.
                found.add(f"{name} dans {where}")


for line in git("rev-list", "--objects", "--all").decode().splitlines():
    sha, _, path = line.partition(" ")
    if not path or path == "tests/donnees_perso.py" or git("cat-file", "-t", sha).strip() != b"blob":
        continue
    data = git("cat-file", "blob", sha)
    if path.endswith(".png"):
        # Seuls les morceaux utiles à l'image sont admis : ni texte, ni date, ni appareil.
        i = 8
        while i + 8 <= len(data):
            n, kind = int.from_bytes(data[i:i + 4], "big"), data[i + 4:i + 8]
            if kind in (b"tEXt", b"iTXt", b"zTXt", b"eXIf", b"tIME"):
                found.add(f"métadonnées d'image dans {path} ({sha[:8]})")
            i += n + 12
    if path.endswith(".webp") and any(k in data for k in (b"EXIF", b"XMP ")):
        found.add(f"métadonnées d'image dans {path} ({sha[:8]})")
    if not SKIP.search(path):
        scan(f"{path} ({sha[:8]})", data.decode(errors="replace"))
for c in git("log", "--all", "--format=%h%x00%ae%x00%ce%x00%B%x01").decode().split("\x01"):
    if c.strip():
        h, ae, ce, body = c.strip().split("\x00", 3)
        for mail in (ae, ce):
            if not (OK_MAIL.search(mail) or mail == "noreply@github.com"):
                found.add(f"adresse d'auteur dans le commit {h}")
        scan(f"le message du commit {h}", body)
if found:
    print("\n".join(sorted(found)))
    sys.exit(f"ECHEC : {len(found)} endroit(s) à corriger")
print("Rien trouvé : fichiers, images, historique et auteurs.")

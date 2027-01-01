#!/usr/bin/env python3
"""Logique de maj/maj.sh avec de faux « docker » et « cosign ». Les essais avec un vrai Docker sont dans tests/maj_reel.sh."""
import json, os, pathlib, signal, subprocess, sys, tempfile, time

ROOT = pathlib.Path(__file__).resolve().parent.parent
REPO = "ghcr.io/tom1419-git/zikasso"
FLUX = "https://github.com/Tom1419-git/zikasso/.github/workflows/images.yml@refs/tags/v"


# --- Faux docker et faux cosign : tout l'état est dans $FAUX/etat.json -------------------------------
def faux(nom, a):
    f = pathlib.Path(os.environ["FAUX"], "etat.json")
    s = json.loads(f.read_text())
    img, ct, line = s["images"], s["conteneurs"], " ".join(a)
    with open(f.parent / "appels", "a") as j: j.write(f"{nom} {line}\n")
    save = lambda: f.write_text(json.dumps(s))

    def image(x):
        x = s["tags"].get(x, x)
        if "@" in x: x = next((i for i, v in img.items() if v["ref"] == x and v["local"]), None)
        return x if x in img and img[x]["local"] else sys.exit(1)

    def coupe(quand):
        if s.get("coupe") == quand:
            s["coupe"] = None; save()
            os.kill(int((f.parent / "pid").read_text()), signal.SIGKILL); sys.exit(1)

    if nom == "cosign":
        v = next(i for i in img.values() if i["ref"] == a[1])
        sys.exit(0 if a[3] == FLUX + v["signe"] and a[5] == "https://token.actions.githubusercontent.com" else 1)
    fmt = a[a.index("--format") + 1] if "--format" in a else ""
    if a[0] == "buildx":
        r = a[3].removesuffix(":latest")
        print(s["registre"].get(r) or sys.exit(1))
    elif a[0] == "pull":
        i = next(v for v in img.values() if v["ref"] == a[2])
        if i.get("perdue"): sys.exit(1)
        i["local"] = True
    elif a[0] == "tag": s["tags"][a[2]] = image(a[1])
    elif a[0] == "ps":
        n = [x.split("service=")[1] for x in a if "service=" in x][0]
        if n in ct: print(n)
    elif a[0] == "inspect" and "Labels" in fmt:
        k = fmt.split('"')[1]
        if a[2] == "image": print(img[image(a[-1])]["labels"].get(k, ""))
        elif a[-1] in ct: print({**img[ct[a[-1]]["image"]]["labels"], **s["compose"]}.get(k, ""))
        else: print(s["compose"].get(k, ""))  # le programme lui-même
    elif a[:2] == ["image", "inspect"]: print(image(a[-1]))
    elif a[:2] == ["image", "rm"]: image(a[2]); img[a[2]]["local"] = False
    elif a[0] == "inspect":
        if a[-1] not in ct: print(s["maj"] if fmt == "{{.Image}}" else sys.exit(1)); return
        c = ct[a[-1]]; i = img[c["image"]]
        if "Mounts" in fmt: print(json.dumps([{"Type": "bind", "Destination": "/data", "Source": s["monte"]}, {"Type": "volume", "Destination": "/maj/etat", "Source": "x"}]))
        elif fmt == "{{.Image}}": print(c["image"])
        else: print(c["image"], "healthy" if c["marche"] and not i.get("cassee") else "starting", 5 if i.get("boucle") else 0)
    elif a[0] == "stop":
        for n in a[3:]: ct[n]["marche"] = False
        save(); coupe("arret")
    elif a[0] == "start": ct[a[1]]["marche"] = True
    elif a[0] == "exec": print(json.dumps({"setup": bool(img[ct[a[1]]["image"]].get("vide"))})) if ct[a[1]]["marche"] else sys.exit(1)
    elif a[0] == "logs": print("journal")
    elif a[0] == "run": s["relais"] = a[a.index("relais"):]
    elif a[0] == "compose" and "config" in a:
        print(json.dumps({"services": {"zikasso": {"image": s["voulue"], **({"build": {}} if s.get("construite") else {}),
            "volumes": [{"type": "bind", "source": s["prevu"], "target": "/data"}, {"type": "volume", "source": "maj-etat", "target": "/maj/etat"}]}}}))
    elif a[0] == "compose" and "up" in a:
        i = image(f"{REPO}:latest")
        ct["zikasso"] = {"image": i, "marche": True}
        if img[i].get("abime"): pathlib.Path(s["data"], "app/users.json").write_text("abîmé")
        save(); coupe("pose")
    else: sys.exit(f"commande inconnue : {line}")
    save()


if os.path.basename(sys.argv[0]) in ("docker", "cosign"):
    faux(os.path.basename(sys.argv[0]), sys.argv[1:]); sys.exit()


# --- Essais -----------------------------------------------------------------------------------------
def empreinte(n): return "sha256:" + f"{n:064x}"


class Banc:
    def __init__(self, **plus):
        self.d = pathlib.Path(tempfile.mkdtemp(prefix="maj-"))
        for p in ("bin", "demande", "etat", "data/app", "data/navidrome/cache", "sauvegardes", "projet"): (self.d / p).mkdir(parents=True)
        (self.d / "data/app/users.json").write_text("alice"); (self.d / "data/navidrome/navidrome.db").write_text("base"); (self.d / "data/navidrome/cache/x").write_text("x")
        for n in ("docker", "cosign"): (self.d / "bin" / n).symlink_to(pathlib.Path(__file__).resolve())
        txt = (ROOT / "maj/maj.sh").read_text()
        avant = "DEMANDE=/demande ETAT=/etat DATA=/data SAUVE=/sauvegardes PROJET=/projet"
        assert avant in txt
        (self.d / "maj.sh").write_text(txt.replace(avant, " ".join(f"{k}={self.d}/{v}" for k, v in (x.split("=/") for x in avant.split()))).replace("sleep 5\n", "sleep 0.1\n").replace("  sleep 2\n", "  sleep 0.1\n"))
        def image(n, v, repo=REPO, **k): return {"ref": f"{repo}@{empreinte(n)}", "local": False, "signe": v, "labels": {"org.opencontainers.image.version": v, "zikasso.compose": "1"}, **k}
        neuve = image(2, plus.pop("version", "1.3.1"), **plus.pop("neuve", {}))
        neuve["labels"]["zikasso.compose"] = plus.pop("niveau", "1")
        vieille = image(1, "1.3.0"); vieille["local"] = True
        m1, m2 = image(3, "1.3.0", REPO + "-maj"), image(4, "1.3.1", REPO + "-maj"); m1["local"] = True
        data = str(self.d / "data/app")
        self.ecrire({"images": {"vieille": vieille, "neuve": neuve, "maj1": m1, "maj2": m2}, "maj": "maj1", "data": str(self.d / "data"),
            "registre": {REPO: empreinte(2), REPO + "-maj": empreinte(4)}, "tags": {f"{REPO}:latest": "vieille"},
            "conteneurs": {"zikasso": {"image": "vieille", "marche": True}, "navidrome": {"image": "vieille", "marche": True}},
            "compose": {"com.docker.compose.project": "zikasso", "com.docker.compose.project.working_dir": str(self.d / "projet"), "com.docker.compose.project.config_files": str(self.d / "projet/compose.yml")},
            "voulue": f"{REPO}:latest", "monte": data, "prevu": data, **plus})
        self.lancer()

    def ecrire(self, s): (self.d / "etat.json").write_text(json.dumps(s))
    def s(self): return json.loads((self.d / "etat.json").read_text())
    def lancer(self):
        self.p = subprocess.Popen(["sh", str(self.d / "maj.sh")], stdout=open(self.d / "sortie", "a"), stderr=subprocess.STDOUT, start_new_session=True,
            env={"PATH": f"{self.d}/bin:{os.environ['PATH']}", "FAUX": str(self.d), "NIVEAU": "1", "MAJ_ATTENTE": "2", "MAJ_PAUSE": "1"})
        (self.d / "pid").write_text(str(self.p.pid))
        self.attendre(lambda: "prêt" in self.sortie() or self.p.poll() is not None)
    def sortie(self): return (self.d / "sortie").read_text()
    def attendre(self, f):
        for _ in range(300):
            try:
                if f(): return
            except ValueError: pass
            time.sleep(.05)
        raise SystemExit("trop long\n" + self.sortie())
    def etat(self):
        p = self.d / "etat/etat.json"
        return json.loads(p.read_text()) if p.exists() else {}
    def demander(self):
        (self.d / "demande/demande").touch()
        self.attendre(lambda: self.p.poll() is not None or not (self.d / "demande/demande").exists() and self.etat().get("etat") != "encours")
        time.sleep(.3)
    def stop(self):
        try: os.killpg(self.p.pid, signal.SIGKILL)
        except ProcessLookupError: pass
        self.p.wait()
    def archives(self): return sorted((self.d / "sauvegardes").glob("avant-*.tar.gz"))


n = 0
def check(nom, ok, b):
    global n
    if not ok: b.stop(); raise SystemExit(f"ECHEC  {nom}\n{b.etat()}\n{b.sortie()}")
    n += 1; print("ok    ", nom)


def res(b): e = b.etat(); return e.get("etat"), e.get("raison")
def intact(b): s = b.s(); return s["conteneurs"]["zikasso"] == {"image": "vieille", "marche": True} and s["conteneurs"]["navidrome"]["marche"] and (b.d / "data/app/users.json").read_text() == "alice"
def appels(b): return (b.d / "appels").read_text()


b = Banc(); b.demander(); s = b.s()
check("réussie", res(b) == ("reussie", "") and b.etat()["version"] == "1.3.1" and s["conteneurs"]["zikasso"]["image"] == "neuve" and s["conteneurs"]["navidrome"]["marche"], b)
noms = subprocess.run(["tar", "tzf", b.archives()[0]], capture_output=True, text=True).stdout.split()
check("sauvegarde complète, sans le cache, lisible par root seul", "app/users.json" in noms and "navidrome/navidrome.db" in noms and "navidrome/cache/x" not in noms and b.archives()[0].stat().st_mode & 0o77 == 0, b)
check("Zikasso et Navidrome arrêtés avant la copie", "stop -t 30 zikasso navidrome" in appels(b), b)
check("image téléchargée et posée par son empreinte", f"pull -q {REPO}@{empreinte(2)}" in appels(b) and f"tag {REPO}@{empreinte(2)} {REPO}:latest" in appels(b), b)
check("ancienne image gardée, journal fermé", s["tags"]["zikasso:avant"] == "vieille" and not (b.d / "sauvegardes/en-cours").exists(), b)
b.attendre(lambda: "passage à la version" in b.sortie()); s = b.s()
check("le programme prépare ensuite son propre remplacement", s.get("relais", [""])[-1] == f"{REPO}-maj@{empreinte(4)}", b)
b.stop()

for nom, k in (("nouvelle version muette", {"cassee": True}), ("nouvelle version qui redémarre en boucle", {"boucle": True, "cassee": True}), ("nouvelle version qui perd les comptes", {"vide": True})):
    b = Banc(neuve={**k, "abime": True}); b.demander()
    check(f"{nom} : ancienne version et données remises", res(b) == ("remise", "demarrage") and intact(b) and len(b.archives()) == 1 and not list((b.d / "data").glob(".app*")), b)
    check("  pas de remplacement du programme après un échec", f"{REPO}-maj" not in appels(b), b); b.stop()

for nom, k, raison in (
    ("signature absente ou d'un autre flux", {"neuve": {"signe": "9.9.9"}}, "signature"),
    ("version plus ancienne", {"version": "1.2.9"}, "ancienne"),
    ("déjà à jour", {"version": "1.3.0"}, "ajour"),
    ("version illisible", {"version": "1.3.1-rc1"}, "signature"),
    ("compose.yml trop ancien pour cette version", {"niveau": "2"}, "compose"),
    ("registre injoignable", {"registre": {}}, "telechargement"),
    ("téléchargement coupé", {"neuve": {"perdue": True}}, "telechargement"),
    ("version figée dans .env", {"voulue": f"{REPO}:1.3.0"}, "figee"),
    ("image construite soi-même", {"voulue": "zikasso:local", "construite": True}, "construite"),
    ("image d'un autre dépôt", {"voulue": "ghcr.io/autre/zikasso:latest"}, "construite"),
    ("réglages qui désignent un autre dossier", {"prevu": "/ailleurs"}, "compose"),
):
    b = Banc(**k); b.demander()
    check(f"refusée : {nom}", res(b) == ("refusee", raison) and intact(b) and "stop" not in appels(b) and not b.archives(), b); b.stop()

b = Banc(); (b.d / "bin/df").write_text("#!/bin/sh\necho t; echo 'x 1 1 10 1% /'\n"); (b.d / "bin/df").chmod(0o755); b.demander()
check("refusée : place insuffisante, rien d'arrêté", res(b) == ("refusee", "place") and intact(b) and "stop" not in appels(b), b); b.stop()

for quand, nom in (("arret", "juste après l'arrêt"), ("pose", "pendant le démarrage de la nouvelle version")):
    b = Banc(coupe=quand, neuve={"abime": True}); (b.d / "demande/demande").touch(); b.p.wait(20); b.stop()
    check(f"coupure {nom} : journal présent", (b.d / "sauvegardes/en-cours").exists(), b)
    (b.d / "sortie").write_text(""); b.lancer()
    check("  au retour, ancienne version et données remises", res(b) == ("remise", "coupure") and intact(b) and not (b.d / "sauvegardes/en-cours").exists(), b); b.stop()

b = Banc(); cible = b.d / "cible"; cible.write_text("intact"); (b.d / "demande/demande").symlink_to(cible)
b.attendre(lambda: not (b.d / "demande/demande").is_symlink())
check("demande par lien symbolique ignorée, cible intacte", cible.read_text() == "intact" and res(b) == (None, None), b)
(b.d / "demande/demande").mkdir(); b.attendre(lambda: not (b.d / "demande/demande").exists())
check("demande sous forme de dossier ignorée", res(b) == (None, None), b); b.stop()

b = Banc(version="1.3.0"); b.demander(); avant = appels(b).count("imagetools")
(b.d / "etat/etat.json").write_text(json.dumps({**b.etat(), "le": int(time.time()) + 60})); (b.d / "demande/demande").touch()
b.attendre(lambda: not (b.d / "demande/demande").exists())
check("demandes trop rapprochées ignorées", appels(b).count("imagetools") == avant, b); b.stop()
print(f"{n} contrôles passés")

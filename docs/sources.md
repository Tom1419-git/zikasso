# slskd, Prowlarr et qBittorrent

[English](en/sources.md) · [Retour au README](../README.md)

Ces outils sont facultatifs et éteints au départ. Une personne administratrice les branche dans **Sources**. Télécharge seulement ce que tu as le droit de télécharger : musique libre, domaine public, œuvres dont l'auteur autorise le partage.

| Outil | Son rôle | Il faut aussi |
|---|---|---|
| [slskd](https://github.com/slskd/slskd) | Cherche et télécharge sur Soulseek, titre par titre | Un compte Soulseek |
| [Prowlarr](https://prowlarr.com) | Cherche des torrents dans les indexeurs que tu choisis | qBittorrent |
| [qBittorrent](https://www.qbittorrent.org) | Télécharge les torrents trouvés | Prowlarr |

## Tu ne les as pas encore

**1.** Dans `.env`, invente une clé et ajoute ton compte Soulseek. `openssl rand -hex 16` fabrique une clé.

```bash
SLSKD_API_KEY=
SOULSEEK_USERNAME=
SOULSEEK_PASSWORD=
```

**2.** Démarre les trois outils :

```bash
docker compose --profile sources up -d
```

Pour n'en prendre qu'un : `docker compose up -d slskd`, ou `docker compose up -d prowlarr qbittorrent`.

**3.** Récupère les accès :

- **slskd** : la clé que tu viens de mettre dans `.env`. Il n'a pas d'interface ouverte.
- **Prowlarr** : ouvre `http://localhost:9696`, crée ton accès, ajoute tes indexeurs, puis copie la clé dans **Settings, General, API Key**.
- **qBittorrent** : le nom est `admin`. `docker compose logs qbittorrent` affiche un mot de passe provisoire. Ouvre `http://localhost:8080` et change-le dans **Tools, Options, WebUI**, sinon il change à chaque démarrage.

Ces deux pages ne répondent que sur la machine elle-même. Pour les ouvrir depuis un autre ordinateur, passe par un tunnel :

```bash
ssh -L 9696:127.0.0.1:9696 -L 8080:127.0.0.1:8080 UTILISATEUR@ADRESSE-DE-LA-MACHINE
```

**4.** Dans Zikasso, ouvre **Admin**, puis **Sources**. Allume chaque service, garde l'adresse proposée, colle l'accès et choisis **Tester la connexion** avant d'enregistrer.

## Tu les as déjà

Ne démarre pas le profil `sources`. Il faut deux choses :

1. **Une adresse que Zikasso peut joindre.** `localhost` désigne son propre conteneur. Utilise l'adresse de la machine, comme `http://ADRESSE-DE-LA-MACHINE:5030`, ou un réseau Docker commun.
2. **Le même dossier de téléchargement.** Zikasso doit voir les fichiers reçus. Mets leur dossier parent dans `DOWNLOADS_DIR`. Zikasso y cherche `soulseek` et `torrents`. Pour d'autres noms, règle `APP_SLSKD_DIR` et `APP_TORRENTS_DIR` avec le chemin vu depuis Zikasso, par exemple `/downloads/complete`.

Les fichiers audio déjà présents dans le dossier Soulseek sont rangés eux aussi, dès le premier démarrage. Pour en laisser de côté, donne des mots à chercher dans le nom des dossiers : `APP_IMPORT_IGNORE=karaoke,instrumental`.

Pour qBittorrent, la page Sources demande aussi le dossier des torrents **tel que qBittorrent le voit**. Dans `.env`, c'est `APP_QBITTORRENT_DIR`.

## Ce qui se passe ensuite

Pour un titre demandé, Zikasso essaie les sources dans l'ordre que tu as choisi. Le fichier reçu est contrôlé, étiqueté, puis copié dans ta bibliothèque. Le torrent d'origine reste en place pour continuer le partage.

Les mots de passe et les clés sont gardés dans `data/app/sources.json`, lisible par le serveur seul. Ils ne sont jamais renvoyés au navigateur. Si tu changes l'adresse d'un service, Zikasso redemande l'accès.

<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/banniere-sombre.webp">
  <img alt="Zikasso. Ton serveur de musique, chez toi, avec Navidrome." src="docs/images/banniere-clair.webp" width="100%">
</picture>

**[Read this in English](README.en.md)**

[Page du projet](https://mayoraz-net.ch/autres-projets/zikasso/)

[![Essais](https://github.com/Tom1419-git/zikasso/actions/workflows/essais.yml/badge.svg)](https://github.com/Tom1419-git/zikasso/actions/workflows/essais.yml)
[![Licence MIT](https://img.shields.io/badge/licence-MIT-ff5d8f)](LICENSE)
[![Docker Compose](https://img.shields.io/badge/Docker-Compose-3dd6c4)](compose.yml)

</div>

Zikasso transforme un dossier de musique en vrai service d'écoute, chez toi, pour toi et tes proches. Tu l'ouvres dans un navigateur, sur ordinateur ou téléphone, et chacun a son compte, ses playlists et ses statistiques.

C'est pour toi si tu as une machine qui reste allumée (vieux PC, NAS, serveur) et l'envie de garder ta musique à la maison. [Navidrome](https://www.navidrome.org) range la bibliothèque en coulisses ; Zikasso s'occupe du reste.

<img src="docs/images/accueil.webp" width="100%" alt="L'accueil de Zikasso sur ordinateur et le lecteur sur téléphone">

<div align="center">

**[Installer avec ton IA](#avec-ton-ia)** &nbsp;·&nbsp; **[Installer à la main](#à-la-main)** &nbsp;·&nbsp; **[Réglages](#réglages)** &nbsp;·&nbsp; **[En cas de panne](#en-cas-de-panne)**

</div>

## Ce que ça fait

<table>
<tr>
<td width="50%" valign="top">
<img src="docs/images/lecture.webp" alt="Le lecteur en plein écran avec les paroles synchronisées">
<h3>Écouter</h3>
Favoris, mix personnel, radio à partir d'un titre, file d'attente, fondu enchaîné, égaliseur, paroles qui défilent, minuteur, et passage de la lecture d'un appareil à l'autre. Sur l'accueil, « À découvrir » propose à chaque compte des artistes absents de la bibliothèque, proches de ceux qu'il écoute, avec la raison et un extrait. Seuls des noms d'artistes partent chez Deezer et iTunes.
</td>
<td width="50%" valign="top">
<img src="docs/images/themes.webp" alt="L'accueil en thème clair et en thème Nord">
<h3>À ton goût</h3>
Neuf thèmes, des couleurs qui suivent la pochette, des playlists avec leur propre image. En français ou en anglais, au choix de chacun.
</td>
</tr>
<tr>
<td width="50%" valign="top">
<img src="docs/images/premier-demarrage.webp" alt="La création du premier compte">
<h3>À plusieurs</h3>
Des comptes simples, créés dans l'appli, ou ton SSO : Authentik, Authelia, Keycloak ou un autre fournisseur OpenID Connect.
</td>
<td width="50%" valign="top">
<img src="docs/images/sources.webp" alt="La page Sources, avec un test de connexion">
<h3>Enrichir</h3>
Envoi de fichiers, import de playlists et, si tu le veux, tes propres slskd, Prowlarr et qBittorrent. Tout cela est éteint au départ.
</td>
</tr>
<tr>
<td width="50%" valign="top">
<img src="docs/images/partager.webp" alt="La fenêtre de partage d'une playlist">
<h3>Partager</h3>
Une playlist à plusieurs, en écoute ou en modification. Ou un lien avec une date de fin, que tu coupes quand tu veux.
</td>
<td width="50%" valign="top">
<img src="docs/images/annee.webp" alt="Le récapitulatif de l'année, avec les heures d'écoute">
<h3>Ton année</h3>
Tes artistes, tes titres et tes heures d'écoute. Chacun voit le sien, et personne d'autre.
</td>
</tr>
</table>

## Installer

Il te faut [Docker](https://docs.docker.com/engine/install/) avec Docker Compose 2.24 ou plus récent. Choisis ton chemin.

### Avec ton IA

Copie ce texte dans un assistant capable de lancer des commandes sur ta machine. Il te posera ses questions, te montrera son plan et attendra ton accord. Avec un simple assistant de discussion, il te donnera les commandes à lancer toi-même.

```text
Aide-moi à installer Zikasso, un serveur de musique : https://github.com/Tom1419-git/zikasso

Avant tout, lis README.md, .env.example, compose.yml et le dossier docs/ de ce dépôt.
Ne te fie pas à ta mémoire : si le dépôt dit autre chose que toi, c'est lui qui a raison.

Pose-moi ensuite ces questions, une par une, en langage simple. Regarde d'abord
toi-même ce que tu peux vérifier sans rien modifier.
1. Sur quelle machine et quel système ? Docker et Docker Compose sont-ils installés ?
2. Où installer Zikasso, et où sont mes musiques ? À quel utilisateur sont ces fichiers ?
3. Le port 4534 est-il libre ?
4. Est-ce que j'écoute seulement à la maison, ou aussi dehors ? Ai-je un nom de domaine
   et un proxy HTTPS (Caddy, Nginx, Traefik...) ?
5. Des comptes simples, ou un SSO (Authentik, Authelia, Keycloak...) ?
6. Est-ce que slskd, Prowlarr, qBittorrent ou Navidrome tournent déjà ? Si oui, on garde
   l'existant et on ne crée pas de doublon. Si non, est-ce que j'en veux ?
7. Comment sauvegarder, et où ?

Résume ensuite ton plan : dossiers, ports, réglages, commandes. Attends mon accord.

Règles à suivre du début à la fin :
- Ne modifie, n'arrête et ne supprime aucun service ni fichier existant sans mon accord.
- Copie tout fichier de réglages avant de le changer.
- Si la machine est un serveur loué ou un réseau partagé, mets APP_BIND=127.0.0.1 avant le
  premier démarrage.
- N'ouvre aucun port sur Internet et ne touche ni au pare-feu ni au proxy sans me demander.
- Ne me demande jamais d'écrire un mot de passe ou une clé dans cette conversation, et ne
  les affiche pas. Dis-moi où les saisir : dans le fichier .env ou dans l'application.
- Si quelque chose échoue, montre-moi l'erreur au lieu de contourner une protection.

À la fin, vérifie : les conteneurs tournent, /healthz répond « ok », la page s'ouvre.
Demande-moi d'afficher moi-même le code d'installation avec « docker compose logs zikasso »,
sans le recopier ici, puis de créer le compte administrateur dans mon navigateur et de lire
un titre. Termine en m'expliquant comment mettre à jour, sauvegarder, revenir en
arrière et tout désinstaller.
```

### À la main

**1. Récupérer Zikasso**

```bash
git clone https://github.com/Tom1419-git/zikasso.git
cd zikasso
cp .env.example .env
```

**2. Indiquer ta musique**

Ouvre `.env` et remplis ces lignes. `id -u` et `id -g` donnent les deux numéros à mettre dans `PUID` et `PGID`.

```bash
MUSIC_DIR=/chemin/vers/ta/musique
PUID=1000
PGID=1000
```

Pas encore de musique ? Ne change rien : un dossier `music` vide sera créé ici.

**3. Démarrer**

```bash
docker compose up -d
```

Docker télécharge les images, pour PC ou ARM 64 bits. Ensuite :

```bash
docker compose ps
```

`navidrome` et `zikasso` doivent être en marche, et `zikasso` afficher `healthy` après quelques instants.

**4. Créer ton compte**

Affiche le code d'installation, à usage unique :

```bash
docker compose logs zikasso
```

Ouvre `http://localhost:4534`, ou `http://ADRESSE-DE-LA-MACHINE:4534` depuis un autre appareil. Entre ce code, un nom et un mot de passe : ce premier compte est l'administrateur. Sans le code, personne ne peut le créer à ta place.

Tes titres apparaissent au fur et à mesure de l'analyse du dossier. Les comptes de tes proches se créent dans **Admin**.

> [!WARNING]
> Au départ, Zikasso répond à tout le réseau, pour que ton téléphone puisse l'ouvrir. Sur un serveur loué ou un réseau partagé, mets `APP_BIND=127.0.0.1` dans `.env` avant de démarrer, puis passe par un [proxy HTTPS](docs/https.md). Un pare-feu comme ufw ne bloque pas toujours les ports ouverts par Docker.

> [!NOTE]
> Zikasso ne supprime et ne modifie aucun de tes fichiers. Il ajoute seulement dans ta bibliothèque ce que toi et tes proches lui envoyez ou lui demandez.

## Sur téléphone

<img src="docs/images/telephone.webp" width="100%" alt="Quatre écrans sur téléphone : accueil, playlist, lecteur et recherche">

Zikasso est une application web : rien à chercher dans un magasin d'applications. Une fois servi en HTTPS, ajoute-le à l'écran d'accueil depuis le menu de partage (iPhone) ou le menu du navigateur (Android). Le mode hors ligne demande aussi le HTTPS.

## Réglages

Tout se règle dans `.env`, puis `docker compose up -d` pour appliquer. Les plus utiles :

| Réglage | À quoi il sert | Au départ |
|---|---|---|
| `MUSIC_DIR` | Dossier de tes musiques | `./music` |
| `DATA_DIR` | Comptes, réglages, base de Navidrome | `./data` |
| `APP_PORT` | Port sur ta machine | `4534` |
| `APP_BIND` | `127.0.0.1` pour ne répondre qu'à cette machine | `0.0.0.0` |
| `APP_PUBLIC_URL` | Adresse complète, obligatoire pour le SSO | vide |
| `APP_EXTERNAL_METADATA` | Fiches, pochettes et découvertes cherchées sur Internet | `true` |
| `APP_STANDBY` | Serveur de secours : écoute, playlists et demandes gardées, sans téléchargement ni changement de fichier. La copie des données entre les deux serveurs est à ta charge | `false` |

Pour aller plus loin :

- [Nom de domaine et HTTPS](docs/https.md)
- [Connexion SSO avec Authentik, Authelia ou Keycloak](docs/sso.md)
- [slskd, Prowlarr et qBittorrent](docs/sources.md)
- [Brancher ta propre source ou la reconnaissance de titres](docs/extensions.md)

## Mettre à jour, sauvegarder, revenir en arrière

**Sauvegarder.** Le dossier `data` et le fichier `.env` suffisent pour retrouver comptes, playlists et réglages. Ils contiennent des mots de passe : garde l'archive en lieu sûr. Ta musique se sauvegarde à part.

```bash
docker compose down
sudo tar czf ../zikasso-sauvegarde.tar.gz .env data
docker compose up -d
```

**Être prévenu d'une nouvelle version** : dans Réglages, l'administrateur peut activer « Signaler les nouvelles versions » (éteint au départ). Le serveur demande alors à GitHub, au plus une fois par jour, la dernière version publiée ; GitHub voit l'adresse du serveur. Rien ne s'installe sans ton clic.

**Mettre à jour**, après une sauvegarde :

```bash
git pull
docker compose pull
docker compose up -d
```

Tes comptes, tes playlists et tes réglages restent en place. C'est pareil si tu viens d'une version 1.0, 1.1 ou 1.2, construite sur ta machine : ces trois commandes passent à l'image toute prête.

Portainer, Unraid et les outils qui surveillent les images Docker, comme [WUD](https://getwud.app), peuvent aussi suivre `ghcr.io/tom1419-git/zikasso`. Ils ne font pas la sauvegarde à ta place.

### Le bouton « Mettre à jour »

Par défaut, ce bouton montre les commandes ci-dessus. Pour qu'il fasse tout lui-même, active le petit programme `zikasso-maj`. Ajoute cette ligne dans `.env` :

```bash
COMPOSE_PROFILES=maj
```

Puis lance `docker compose up -d`. Si `.env` contient déjà `COMPOSE_PROFILES`, ajoute `maj` après une virgule.

À chaque clic de l'administrateur, il vérifie la signature de la dernière version officielle, arrête la musique une à deux minutes, sauvegarde `data/app` et `data/navidrome` dans `sauvegardes` (les trois dernières sont gardées), installe la version et contrôle qu'elle répond. Si quelque chose rate, même une coupure de courant, l'ancienne version et les données de Zikasso reviennent. Il ne touche jamais à ta musique. Il ne change ni Navidrome, ni `compose.yml` : si une version en a besoin, il ne fait rien et le bouton montre les commandes.

> [!IMPORTANT]
> **Ses droits.** Pour remplacer un conteneur, ce programme reçoit la prise Docker : il peut donc tout faire sur ta machine, comme un administrateur. Il n'ouvre aucun port. Zikasso, lui, n'a jamais cet accès : il dépose seulement une demande vide, sans adresse, sans commande et sans numéro de version. Si cela ne te convient pas, n'active rien et garde les commandes.

Il est prévu pour une installation sous Linux avec le `compose.yml` de ce dépôt. Avec Portainer ou Unraid, garde leur propre bouton.

### Revenir en arrière

Dans `.env`, indique la version voulue, par exemple `ZIKASSO_VERSION=1.3.0` (les images existent à partir de la 1.3.0), puis remets la sauvegarde faite avec cette version :

```bash
docker compose down
sudo mv data data-abandonne
sudo tar xzf ../zikasso-sauvegarde.tar.gz data
docker compose up -d
```

Retire cette ligne de `.env` pour recevoir à nouveau les mises à jour.

### Construire toi-même

Ajoute `COMPOSE_FILE=compose.yml:compose.construire.yml` dans `.env`. Mets ensuite à jour avec `git pull` puis `docker compose up -d --build`.

**Désinstaller.** `docker compose down --volumes` arrête et retire les conteneurs. Tes dossiers `data` et `music` restent là tant que tu ne les effaces pas.

## En cas de panne

Premier réflexe : `docker compose logs --tail 50 zikasso navidrome`.

| Ce que tu vois | Ce qu'il faut faire |
|---|---|
| La page ne s'ouvre pas | `docker compose ps`. Si `zikasso` n'est pas là, son journal dit quel réglage corriger. |
| « port is already allocated » | Un autre service utilise le port : change `APP_PORT` dans `.env`. |
| La bibliothèque reste vide | Vérifie `MUSIC_DIR`, puis que `PUID` et `PGID` ont le droit de lire ce dossier. Relance l'analyse dans **Admin**. |
| Un envoi de fichier échoue | `PUID` et `PGID` doivent aussi pouvoir écrire dans le dossier de musique. |
| Mot de passe oublié | `docker compose exec zikasso serveur reset-password NOM` en donne un provisoire. |
| `preparation` est arrêté | C'est normal : il prépare les dossiers, puis s'arrête. |

## Sécurité et limites

- Les mots de passe sont enregistrés sous forme d'empreinte Argon2. Les clés des outils ne sont ni affichées, ni renvoyées au navigateur.
- Navidrome n'a aucun port ouvert. Les deux conteneurs tournent sans droits d'administrateur, avec un système de fichiers en lecture seule.
- Zikasso installe son propre Navidrome. Si tu en as déjà un, il n'est pas touché, mais ses comptes et ses playlists ne sont pas repris.
- Un lien de partage demande un compte. L'administrateur peut autoriser l'écoute sans compte, éteinte au départ : à toi de vérifier que tu en as le droit pour cette musique.
- La radio et le récapitulatif sont calculés chez toi, à partir de ta bibliothèque. Les heures sont comptées à partir de l'installation.
- L'envoi accepte MP3, FLAC et M4A.
- Pour écouter hors de chez toi, passe par un proxy HTTPS ou un VPN. N'expose pas le port 4534 directement sur Internet.
- Une faille à signaler ? Lis [SECURITY.md](SECURITY.md).

## Ce qui est éprouvé, ce qui reste à essayer

**Au quotidien.** Zikasso vient d'une application personnelle utilisée chaque jour, à plusieurs, sur ordinateur et téléphone. La lecture, le fondu, l'égaliseur, les paroles, les playlists, les imports et le mode hors ligne en sont repris.

**Écrit pour cette version.** Les comptes, le SSO intégré, la page Sources, les favoris, le partage, la radio, le récapitulatif, l'anglais et l'installation Docker sont nouveaux. Ils sont testés automatiquement à chaque changement, sur Linux 64 bits : installation neuve, comptes, envoi et lecture d'un titre, favoris, partage, sauvegarde et restauration, SSO avec un vrai Keycloak, connexion aux vrais slskd, Prowlarr et qBittorrent. La recherche et l'import depuis ces trois outils sont testés avec des services simulés.

**Reste à essayer.** Raspberry Pi et autres machines ARM, Docker sur Windows ou Mac, SSO avec Authentik et Authelia, l'installation guidée par une IA, et cette version précise sur un vrai iPhone, un vrai Android et en AirPlay. Ton retour est le bienvenu.

## Licence et mentions

Zikasso est sous [licence MIT](LICENSE) : tu peux l'utiliser, le modifier et le partager, en gardant la mention de licence. Les projets sur lesquels il s'appuie sont dans [CREDITS.md](CREDITS.md).

Zikasso ne fournit aucune musique et n'est lié ni à Navidrome, ni aux services cités. Tu restes responsable de ce que tu ajoutes : respecte le droit d'auteur de ton pays. Les artistes, titres et pochettes des captures sont inventés.

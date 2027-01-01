<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/banner-dark.webp">
  <img alt="Zikasso. Your own music server, at home, with Navidrome." src="docs/images/banner-light.webp" width="100%">
</picture>

**[Lire en français](README.md)**

[Project page](https://mayoraz-net.ch/en/other-projects/zikasso/)

[![Tests](https://github.com/Tom1419-git/zikasso/actions/workflows/essais.yml/badge.svg)](https://github.com/Tom1419-git/zikasso/actions/workflows/essais.yml)
[![MIT licence](https://img.shields.io/badge/licence-MIT-ff5d8f)](LICENSE)
[![Docker Compose](https://img.shields.io/badge/Docker-Compose-3dd6c4)](compose.yml)

</div>

Zikasso turns a music folder into a real listening service, at home, for you and the people close to you. Open it in a browser, on a computer or a phone. Everyone gets their own account, playlists and statistics.

It is for you if you have a machine that stays on (an old PC, a NAS, a server) and want to keep your music at home. [Navidrome](https://www.navidrome.org) manages the library behind the scenes; Zikasso does the rest.

<img src="docs/images/home.webp" width="100%" alt="The Zikasso home page on a computer and the player on a phone">

<div align="center">

**[Install with your AI](#with-your-ai)** &nbsp;·&nbsp; **[Install by hand](#by-hand)** &nbsp;·&nbsp; **[Settings](#settings)** &nbsp;·&nbsp; **[Troubleshooting](#troubleshooting)**

</div>

## What it does

<table>
<tr>
<td width="50%" valign="top">
<img src="docs/images/player.webp" alt="The full-screen player with synced lyrics">
<h3>Listen</h3>
Favourites, personal mix, radio from any track, queue, crossfade, equaliser, scrolling lyrics, sleep timer, and playback that moves from one device to another. On the home page, “To discover” suggests to each account artists missing from the library, close to the ones it listens to, with the reason and a preview. Only artist names are sent to Deezer and iTunes.
</td>
<td width="50%" valign="top">
<img src="docs/images/themes-en.webp" alt="The home page in the light theme and the Nord theme">
<h3>Your style</h3>
Nine themes, colours that follow the cover art, playlists with their own picture. In English or French, as each person prefers.
</td>
</tr>
<tr>
<td width="50%" valign="top">
<img src="docs/images/first-start.webp" alt="Creating the first account">
<h3>Together</h3>
Simple accounts created in the app, or your own SSO: Authentik, Authelia, Keycloak or any other OpenID Connect provider.
</td>
<td width="50%" valign="top">
<img src="docs/images/sources-en.webp" alt="The Sources page with a connection test">
<h3>Grow</h3>
File uploads, playlist imports and, if you want them, your own slskd, Prowlarr and qBittorrent. All of this is off by default.
</td>
</tr>
<tr>
<td width="50%" valign="top">
<img src="docs/images/share.webp" alt="The window for sharing a playlist">
<h3>Share</h3>
A playlist for several people, to listen or to edit. Or a link with an end date that you can cut off at any time.
</td>
<td width="50%" valign="top">
<img src="docs/images/year.webp" alt="The yearly recap with listening hours">
<h3>Your year</h3>
Your artists, your tracks and your listening hours. Everyone sees their own, and nobody else's.
</td>
</tr>
</table>

## Install

You need [Docker](https://docs.docker.com/engine/install/) with Docker Compose 2.24 or newer. Pick your path.

### With your AI

Copy this text into an assistant that can run commands on your machine. It will ask its questions, show you its plan and wait for your approval. A chat-only assistant will give you the commands to run yourself.

```text
Help me install Zikasso, a music server: https://github.com/Tom1419-git/zikasso

First, read README.en.md, .env.example, compose.yml and the docs/en/ folder of that repository.
Do not rely on your memory: if the repository says something different, the repository is right.

Then ask me these questions, one at a time, in plain language. First check for yourself
whatever you can check without changing anything.
1. Which machine and which system? Are Docker and Docker Compose installed?
2. Where should Zikasso go, and where is my music? Which user owns those files?
3. Is port 4534 free?
4. Will I listen only at home, or also away? Do I have a domain name and an HTTPS
   proxy (Caddy, Nginx, Traefik...)?
5. Simple accounts, or SSO (Authentik, Authelia, Keycloak...)?
6. Are slskd, Prowlarr, qBittorrent or Navidrome already running? If so, we keep them and
   do not create duplicates. If not, do I want them?
7. How should backups be made, and where?

Then summarise your plan: folders, ports, settings, commands. Wait for my approval.

Rules to follow from start to finish:
- Do not change, stop or delete any existing service or file without my approval.
- Copy any configuration file before changing it.
- If the machine is a rented server or on a shared network, set APP_BIND=127.0.0.1 before the
  first start.
- Do not open any port to the Internet, and do not touch the firewall or the proxy, without
  asking me.
- Never ask me to write a password or a key in this conversation, and never display one.
  Tell me where to enter it: in the .env file or in the application.
- If something fails, show me the error instead of working around a protection.

At the end, check that the containers are running, that /healthz answers "ok" and that the
page opens. Ask me to display the setup code myself with "docker compose logs zikasso",
without copying it here, then to create the administrator account in my browser and play a
track. Finish by explaining how to update, back up, roll back and uninstall.
```

### By hand

**1. Get Zikasso**

```bash
git clone https://github.com/Tom1419-git/zikasso.git
cd zikasso
cp .env.example .env
```

**2. Point it to your music**

Open `.env` and fill in these lines. `id -u` and `id -g` give the two numbers for `PUID` and `PGID`.

```bash
MUSIC_DIR=/path/to/your/music
PUID=1000
PGID=1000
```

No music yet? Change nothing: an empty `music` folder will be created here.

**3. Start**

```bash
docker compose up -d
```

Docker downloads the images, for PC or 64-bit ARM. Then:

```bash
docker compose ps
```

`navidrome` and `zikasso` must be running, and `zikasso` must show `healthy` after a few moments.

**4. Create your account**

Show the one-time setup code:

```bash
docker compose logs zikasso
```

Open `http://localhost:4534`, or `http://MACHINE-ADDRESS:4534` from another device. Enter that code, a name and a password: this first account is the administrator. Without the code, nobody can create it before you.

Your tracks appear as the folder is scanned. Create accounts for other people in **Admin**.

> [!WARNING]
> By default, Zikasso answers the whole network so that your phone can open it. On a rented server or a shared network, set `APP_BIND=127.0.0.1` in `.env` before starting, then use an [HTTPS proxy](docs/en/https.md). A firewall such as ufw does not always block ports opened by Docker.

> [!NOTE]
> Zikasso never deletes or changes your files. It only adds to your library what you and the people close to you upload or request.

## On your phone

<img src="docs/images/phone.webp" width="100%" alt="Four phone screens: home, playlist, player and search">

Zikasso is a web application: there is nothing to look for in an app store. Once it is served over HTTPS, add it to your home screen from the share menu (iPhone) or the browser menu (Android). Offline mode needs HTTPS too.

## Settings

Everything is set in `.env`; run `docker compose up -d` to apply. The most useful ones:

| Setting | What it is for | Default |
|---|---|---|
| `MUSIC_DIR` | Your music folder | `./music` |
| `DATA_DIR` | Accounts, settings, Navidrome database | `./data` |
| `APP_PORT` | Port on your machine | `4534` |
| `APP_BIND` | `127.0.0.1` to answer only on this machine | `0.0.0.0` |
| `APP_PUBLIC_URL` | Full address, required for SSO | empty |
| `APP_EXTERNAL_METADATA` | Look up details, covers and discoveries on the Internet | `true` |
| `APP_STANDBY` | Backup server: playback, playlists and saved requests, but no downloads and no file changes. Copying the data between the two servers is up to you | `false` |

Going further:

- [Domain name and HTTPS](docs/en/https.md)
- [SSO with Authentik, Authelia or Keycloak](docs/en/sso.md)
- [slskd, Prowlarr and qBittorrent](docs/en/sources.md)
- [Plug in your own source or track recognition](docs/en/extensions.md)

## Update, back up, roll back

**Back up.** The `data` folder and the `.env` file are enough to get accounts, playlists and settings back. They contain passwords, so keep the archive somewhere safe. Back up your music separately.

```bash
docker compose down
sudo tar czf ../zikasso-backup.tar.gz .env data
docker compose up -d
```

**Hear about new versions**: in Settings, the administrator can turn on “Notify about new versions” (off by default). The server then asks GitHub for the latest release, at most once a day; GitHub sees the server address. Nothing is installed unless you click.

**Update**, after a backup:

```bash
git pull
docker compose pull
docker compose up -d
```

Your accounts, playlists and settings stay in place. The same goes if you come from version 1.0, 1.1 or 1.2, built on your machine: these three commands switch to the ready-made image.

Portainer, Unraid and tools that watch Docker images, such as [WUD](https://getwud.app), can also follow `ghcr.io/tom1419-git/zikasso`. They do not make the backup for you.

### The “Update” button

By default, this button shows the commands above. To let it do everything, turn on the small `zikasso-maj` helper. Add this line to `.env`:

```bash
COMPOSE_PROFILES=maj
```

Then run `docker compose up -d`. If `.env` already has `COMPOSE_PROFILES`, add `maj` after a comma.

On each click by the administrator, it checks the signature of the latest official version, stops the music for a minute or two, backs up `data/app` and `data/navidrome` into `sauvegardes` (the last three are kept), installs the version and checks that it responds. If anything fails, even a power cut, the previous version and the Zikasso data come back. It never touches your music. It changes neither Navidrome nor `compose.yml`: if a version needs that, it does nothing and the button shows the commands.

> [!IMPORTANT]
> **Its rights.** To replace a container, this helper is given the Docker socket, so it can do anything on your machine, like an administrator. It opens no port. Zikasso itself never gets this access: it only leaves an empty request, with no address, no command and no version number. If you are not comfortable with that, leave it off and use the commands.

It is meant for a Linux installation using the `compose.yml` from this repository. With Portainer or Unraid, keep using their own button.

### Roll back

In `.env`, set the version you want, for example `ZIKASSO_VERSION=1.3.0` (images exist from 1.3.0 on), then restore the backup made with that version:

```bash
docker compose down
sudo mv data data-old
sudo tar xzf ../zikasso-backup.tar.gz data
docker compose up -d
```

Remove that line from `.env` to receive updates again.

### Build it yourself

Add `COMPOSE_FILE=compose.yml:compose.construire.yml` to `.env`. Then update with `git pull` followed by `docker compose up -d --build`.

**Uninstall.** `docker compose down --volumes` stops and removes the containers. Your `data` and `music` folders stay until you delete them.

## Troubleshooting

Start with `docker compose logs --tail 50 zikasso navidrome`.

| What you see | What to do |
|---|---|
| The page does not open | Run `docker compose ps`. If `zikasso` is missing, its log says which setting to fix. |
| "port is already allocated" | Another service uses the port: change `APP_PORT` in `.env`. |
| The library stays empty | Check `MUSIC_DIR`, then that `PUID` and `PGID` may read that folder. Scan again in **Admin**. |
| An upload fails | `PUID` and `PGID` must also be able to write to the music folder. |
| Forgotten password | `docker compose exec zikasso serveur reset-password NAME` gives a temporary one. |
| `preparation` has stopped | This is normal: it prepares the folders, then stops. |

## Security and limits

- Passwords are stored as Argon2 hashes. The tools' keys are never displayed or sent back to the browser.
- Navidrome has no open port. Both containers run without administrator rights, on a read-only file system.
- Zikasso installs its own Navidrome. If you already have one it is left alone, but its accounts and playlists are not imported.
- A share link requires an account. The administrator can allow listening without one, which is off by default: make sure you have the right to do so for that music.
- Radio and the yearly recap are computed at home, from your own library. Hours are counted from the day you install Zikasso.
- Uploads accept MP3, FLAC and M4A.
- To listen away from home, use an HTTPS proxy or a VPN. Do not expose port 4534 directly to the Internet.
- Found a vulnerability? Read [SECURITY.md](SECURITY.md).

## What is proven, what is left to try

**Every day.** Zikasso comes from a personal application used daily by several people, on computers and phones. Playback, crossfade, equaliser, lyrics, playlists, imports and offline mode come from it.

**Written for this version.** Accounts, built-in SSO, the Sources page, favourites, sharing, radio, the yearly recap, English and the Docker installation are new. They are tested automatically on every change, on 64-bit Linux: fresh install, accounts, uploading and playing a track, favourites, sharing, backup and restore, SSO with a real Keycloak, connection to the real slskd, Prowlarr and qBittorrent. Searching and importing from those three tools is tested with simulated services.

**Left to try.** Raspberry Pi and other ARM machines, Docker on Windows or Mac, SSO with Authentik and Authelia, the AI-guided installation, and this exact version on a real iPhone, a real Android phone and over AirPlay. Your feedback is welcome.

## Licence and credits

Zikasso is released under the [MIT licence](LICENSE): you may use, change and share it as long as you keep the licence notice. The projects it builds on are listed in [CREDITS.md](CREDITS.md).

Zikasso provides no music and is not affiliated with Navidrome or the services mentioned. You are responsible for what you add: respect the copyright law of your country. The artists, titles and covers in the screenshots are made up.

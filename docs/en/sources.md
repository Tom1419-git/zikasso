# slskd, Prowlarr and qBittorrent

[Français](../sources.md) · [Back to the README](../../README.en.md)

These tools are optional and off by default. An administrator connects them in **Sources**. Only download what you are allowed to: free music, public domain works, or works whose author allows sharing.

| Tool | What it does | Also needed |
|---|---|---|
| [slskd](https://github.com/slskd/slskd) | Searches and downloads from Soulseek, track by track | A Soulseek account |
| [Prowlarr](https://prowlarr.com) | Searches for torrents in the indexers you choose | qBittorrent |
| [qBittorrent](https://www.qbittorrent.org) | Downloads the torrents that were found | Prowlarr |

## You do not have them yet

**1.** In `.env`, make up a key and add your Soulseek account. `openssl rand -hex 16` creates a key.

```bash
SLSKD_API_KEY=
SOULSEEK_USERNAME=
SOULSEEK_PASSWORD=
```

**2.** Start the three tools:

```bash
docker compose --profile sources up -d
```

To use only one: `docker compose up -d slskd`, or `docker compose up -d prowlarr qbittorrent`.

**3.** Get the credentials:

- **slskd**: the key you just put in `.env`. It has no open web page.
- **Prowlarr**: open `http://localhost:9696`, create your sign-in, add your indexers, then copy the key from **Settings, General, API Key**.
- **qBittorrent**: the user name is `admin`. `docker compose logs qbittorrent` shows a temporary password. Open `http://localhost:8080` and change it in **Tools, Options, WebUI**, otherwise it changes at every start.

Those two pages only answer on the machine itself. To open them from another computer, use a tunnel:

```bash
ssh -L 9696:127.0.0.1:9696 -L 8080:127.0.0.1:8080 USER@MACHINE-ADDRESS
```

**4.** In Zikasso, open **Admin**, then **Sources**. Turn each service on, keep the suggested address, paste the credentials and test the connection before saving.

## You already have them

Do not start the `sources` profile. Two things are needed:

1. **An address Zikasso can reach.** `localhost` means its own container. Use the machine's address, such as `http://MACHINE-ADDRESS:5030`, or a shared Docker network.
2. **The same download folder.** Zikasso must see the files. Set their parent folder as `DOWNLOADS_DIR`. Zikasso looks for `soulseek` and `torrents` inside. For other names, set `APP_SLSKD_DIR` and `APP_TORRENTS_DIR` to the path as seen from Zikasso, for example `/downloads/complete`.

Audio files already in the Soulseek folder are added to the library too, from the first start. To leave some out, give words to look for in folder names: `APP_IMPORT_IGNORE=karaoke,instrumental`.

For qBittorrent, the Sources page also asks for the torrent folder **as qBittorrent sees it**. In `.env`, it is `APP_QBITTORRENT_DIR`.

## What happens next

For each requested track, Zikasso tries the sources in the order you chose. The file is checked, tagged, then copied into your library. The original torrent stays in place so that it can keep seeding.

Passwords and keys are stored in `data/app/sources.json`, readable by the server only. They are never sent back to the browser. If you change a service's address, Zikasso asks for its credentials again.

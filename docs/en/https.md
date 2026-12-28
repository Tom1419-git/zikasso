# Domain name and HTTPS

[Français](../https.md) · [Back to the README](../../README.en.md)

You need HTTPS to listen away from home, to install Zikasso on a home screen and to use offline mode. It is handled by a reverse proxy in front of Zikasso.

In `.env`:

```bash
APP_PUBLIC_URL=https://music.example.org
# If the proxy runs on the same machine, outside Docker:
APP_BIND=127.0.0.1
```

Then run `docker compose up -d`.

Zikasso needs its own name, such as `music.example.org`. A path such as `example.org/music` does not work.

## Caddy

```text
music.example.org {
    reverse_proxy 127.0.0.1:4534
}
```

## Nginx

```nginx
location / {
    proxy_pass http://127.0.0.1:4534;
    proxy_set_header Host $host;
    proxy_set_header X-Forwarded-Proto $scheme;
    proxy_http_version 1.1;
    proxy_buffering off;
    proxy_request_buffering off;
    client_max_body_size 200m;
}
```

## A proxy that runs in Docker

It cannot reach `127.0.0.1`, which means its own container. Put Zikasso and the proxy on the same Docker network, and point the proxy to `http://zikasso:4534`.

## Good to know

- Failed passwords are counted per address. Behind a proxy, every visitor has the proxy's address: after too many failures, an account is locked for 15 minutes for everyone.
- These examples follow the proxies' own documentation. They are not part of the automated tests.

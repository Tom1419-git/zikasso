# Nom de domaine et HTTPS

[English](en/https.md) · [Retour au README](../README.md)

Le HTTPS est nécessaire pour écouter hors de chez toi, installer Zikasso sur l'écran d'accueil et utiliser le mode hors ligne. Il passe par un proxy placé devant Zikasso.

Dans `.env` :

```bash
APP_PUBLIC_URL=https://musique.example.org
# Si le proxy tourne sur la même machine, hors de Docker :
APP_BIND=127.0.0.1
```

Puis `docker compose up -d`.

Zikasso doit avoir son propre nom, comme `musique.example.org`. Une adresse du type `example.org/musique` ne marche pas.

## Caddy

```text
musique.example.org {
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

## Un proxy lui-même dans Docker

Il ne peut pas joindre `127.0.0.1` : ce nom désigne son propre conteneur. Mets Zikasso et le proxy dans un même réseau Docker, et donne au proxy l'adresse `http://zikasso:4534`.

## À savoir

- Les essais de mot de passe sont comptés par adresse. Derrière un proxy, tous les visiteurs ont celle du proxy : après trop d'erreurs, un compte est bloqué 15 minutes pour tout le monde.
- Ces exemples suivent la documentation des proxys. Ils n'ont pas été essayés automatiquement avec Zikasso.

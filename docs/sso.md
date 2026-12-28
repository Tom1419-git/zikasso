# Connexion SSO

[English](en/sso.md) · [Retour au README](../README.md)

Zikasso accepte tout fournisseur OpenID Connect. L'essai automatique utilise Keycloak ; les réglages d'Authentik et d'Authelia suivent leur documentation et n'ont pas encore été essayés.

## 1. Chez ton fournisseur

Crée une application OpenID Connect confidentielle (avec un secret) et donne cette adresse de retour, exactement :

```text
https://musique.example.org/api/auth/oidc/callback
```

Demande les informations `openid`, `profile` et `email`. Pour utiliser les groupes, le fournisseur doit les envoyer dans un champ `groups`.

## 2. Dans `.env`

```bash
APP_PUBLIC_URL=https://musique.example.org
APP_OIDC_ISSUER=
APP_OIDC_CLIENT_ID=
APP_OIDC_CLIENT_SECRET=
APP_OIDC_NAME=Authentik
APP_OIDC_ADMIN_GROUP=musique-admin
APP_OIDC_ALLOWED_GROUP=musique
```

Puis `docker compose up -d`. Un bouton SSO apparaît sur la page de connexion.

| Fournisseur | `APP_OIDC_ISSUER` |
|---|---|
| Authentik | `https://sso.example.org/application/o/NOM-DE-L-APPLICATION/` |
| Authelia | `https://sso.example.org` |
| Keycloak | `https://sso.example.org/realms/NOM-DU-ROYAUME` |

Avec Keycloak, ajoute au client un « mapper » de type **Group Membership**, nommé `groups`, avec **Full group path** désactivé.

## 3. Qui a accès, et qui administre

- `APP_OIDC_ALLOWED_GROUP` : seuls les membres de ce groupe entrent. Vide : toute personne connue du fournisseur entre.
- `APP_OIDC_ADMIN_GROUP` : les membres de ce groupe administrent Zikasso. Vide : la toute première personne connectée est administratrice, si aucun compte n'existe.
- Un compte SSO ne prend jamais la place d'un compte local du même nom. La connexion est refusée tant que le nom est pris.
- `APP_LOCAL_LOGIN=false` retire la connexion par mot de passe. Vérifie d'abord que le SSO marche.

## En cas d'erreur

`docker compose logs --tail 30 zikasso` donne la raison sur une ligne « SSO : ». Le plus souvent, l'adresse de retour ou `APP_OIDC_ISSUER` diffère d'un caractère. Pour comparer, ouvre `APP_OIDC_ISSUER` suivi de `/.well-known/openid-configuration` : la valeur `issuer` affichée est la bonne.

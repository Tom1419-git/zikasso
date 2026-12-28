# Single sign-on

[Français](../sso.md) · [Back to the README](../../README.en.md)

Zikasso works with any OpenID Connect provider. The automated test uses Keycloak; the Authentik and Authelia settings follow their documentation and have not been tried yet.

## 1. At your provider

Create a confidential OpenID Connect application (with a secret) and enter this exact redirect address:

```text
https://music.example.org/api/auth/oidc/callback
```

Allow the `openid`, `profile` and `email` scopes. To use groups, the provider must send them in a `groups` claim.

## 2. In `.env`

```bash
APP_PUBLIC_URL=https://music.example.org
APP_OIDC_ISSUER=
APP_OIDC_CLIENT_ID=
APP_OIDC_CLIENT_SECRET=
APP_OIDC_NAME=Authentik
APP_OIDC_ADMIN_GROUP=music-admin
APP_OIDC_ALLOWED_GROUP=music
```

Then run `docker compose up -d`. An SSO button appears on the sign-in page.

| Provider | `APP_OIDC_ISSUER` |
|---|---|
| Authentik | `https://sso.example.org/application/o/APPLICATION-SLUG/` |
| Authelia | `https://sso.example.org` |
| Keycloak | `https://sso.example.org/realms/REALM-NAME` |

With Keycloak, add a **Group Membership** mapper named `groups` to the client, with **Full group path** turned off.

## 3. Who gets in, and who is an administrator

- `APP_OIDC_ALLOWED_GROUP`: only members of this group get in. Empty: anyone known to the provider gets in.
- `APP_OIDC_ADMIN_GROUP`: members of this group are Zikasso administrators. Empty: the very first person to sign in is the administrator, if no account exists yet.
- An SSO account never takes over a local account with the same name. Sign-in is refused while the name is taken.
- `APP_LOCAL_LOGIN=false` removes password sign-in. Check that SSO works first.

## If it fails

`docker compose logs --tail 30 zikasso` gives the reason on a line starting with "SSO :". Most often the redirect address or `APP_OIDC_ISSUER` is off by one character. To compare, open `APP_OIDC_ISSUER` followed by `/.well-known/openid-configuration`: the `issuer` value shown there is the right one.

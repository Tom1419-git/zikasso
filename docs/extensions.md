# Brancher ta propre commande

[English](en/extensions.md) · [Retour au README](../README.md)

Zikasso peut appeler deux programmes que tu fournis. Les secrets de Zikasso ne leur sont pas transmis.

## Une source de musique

`APP_SOURCE_COMMAND` est appelée ainsi :

```text
<commande> <artiste> <titre> <dossier>
```

Elle dépose **un seul** fichier MP3, FLAC ou M4A dans le dossier, puis se termine avec le code 0. Un autre code veut dire « rien trouvé ». Elle a 15 minutes. Zikasso contrôle le fichier, l'étiquette et le range dans `Imports`. Il n'écrase jamais un fichier.

## La reconnaissance d'un titre au micro

`APP_RECOGNIZE_COMMAND` est appelée ainsi, avec 40 secondes pour répondre :

```text
<commande> <fichier audio>
```

Elle écrit une ligne JSON :

```json
{"found": true, "title": "Titre", "artist": "Artiste", "album": "Album", "cover": "https://example.org/pochette.jpg"}
```

ou `{"found": false}`. Le bouton du micro apparaît dans la recherche. Le navigateur exige le HTTPS pour ouvrir le micro.

## Ajouter le programme à l'image

L'image ne contient que Python, FFmpeg et les outils de base d'Alpine. Pour un programme plus riche, crée ta propre image à partir de celle de Zikasso, puis un fichier `compose.override.yml` :

```yaml
services:
  zikasso:
    environment:
      APP_SOURCE_COMMAND: /modules/ma-source
    volumes:
      - ./modules:/modules:ro
```

Le programme doit être exécutable (`chmod +x`). Utilise seulement des commandes auxquelles tu fais confiance : elles peuvent lire et modifier ta bibliothèque.

## Changer un texte, le nom ou les couleurs

- L'interface est écrite en français. Sa version anglaise est fabriquée à la construction, à partir de `langues/en.json`. `python3 tests/textes.py` signale tout texte sans traduction.
- Le nom, les couleurs et les logos sont dans `marque/`. `logo-masque.png` est l'icône d'Android : garde le dessin au centre, car ses bords sont rognés.

Ajoute ensuite `COMPOSE_FILE=compose.yml:compose.construire.yml` dans `.env`, puis construis l'image avec `docker compose up -d --build`.

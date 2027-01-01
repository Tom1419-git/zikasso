# Plug in your own command

[Français](../extensions.md) · [Back to the README](../../README.en.md)

Zikasso can call two programs that you provide. They do not receive Zikasso's secrets.

## A music source

`APP_SOURCE_COMMAND` is called like this:

```text
<command> <artist> <title> <folder>
```

It puts **exactly one** MP3, FLAC or M4A file in the folder, then exits with code 0. Any other code means "nothing found". It has 15 minutes. Zikasso checks the file, tags it and stores it in `Imports`. It never overwrites a file.

## Recognising a track with the microphone

`APP_RECOGNIZE_COMMAND` is called like this, with 40 seconds to answer:

```text
<command> <audio file>
```

It prints one line of JSON:

```json
{"found": true, "title": "Title", "artist": "Artist", "album": "Album", "cover": "https://example.org/cover.jpg"}
```

or `{"found": false}`. The microphone button then appears in the search page. Browsers require HTTPS to use the microphone.

## Adding the program to the image

The image only contains Python, FFmpeg and the basic Alpine tools. For anything more, build your own image on top of the Zikasso one, then add a `compose.override.yml` file:

```yaml
services:
  zikasso:
    environment:
      APP_SOURCE_COMMAND: /modules/my-source
    volumes:
      - ./modules:/modules:ro
```

The program must be executable (`chmod +x`). Only use commands you trust: they can read and change your library.

## Change a text, the name or the colours

- The interface is written in French. Its English version is made at build time from `langues/en.json`. `python3 tests/textes.py` reports any text without a translation.
- The name, colours and logos are in `marque/`. `logo-masque.png` is the Android icon: keep the drawing in the centre, because its edges are cropped.

Then add `COMPOSE_FILE=compose.yml:compose.construire.yml` to `.env` and build the image with `docker compose up -d --build`.

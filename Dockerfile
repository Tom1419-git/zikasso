# 1. Construction du serveur
FROM rust:1.100.1-alpine3.24 AS construction
RUN apk add --no-cache build-base
WORKDIR /src
COPY Cargo.toml Cargo.lock build.rs ./
COPY marque ./marque
COPY langues ./langues
COPY static ./static
COPY src ./src
RUN cargo build --release --locked

# 2. Image finale : le serveur, ffmpeg et le petit programme d'étiquetage
FROM alpine:3.24.4
RUN apk add --no-cache ca-certificates ffmpeg python3 tzdata
COPY --from=construction /src/target/release/serveur /usr/local/bin/serveur
COPY outils/tagger.py /usr/local/share/serveur/tagger.py
# « image » : image officielle. « source » : construite par toi. Sert à montrer les bonnes commandes.
ARG INSTALL=source
ARG VERSION=
ARG REVISION=
LABEL org.opencontainers.image.title="Zikasso" \
      org.opencontainers.image.description="Ton serveur de musique, chez toi, avec Navidrome" \
      org.opencontainers.image.source="https://github.com/Tom1419-git/zikasso" \
      org.opencontainers.image.licenses="MIT" \
      org.opencontainers.image.version="$VERSION" \
      org.opencontainers.image.revision="$REVISION" \
      zikasso.compose="1"
ENV APP_LISTEN=0.0.0.0:4534 PYTHONDONTWRITEBYTECODE=1 APP_INSTALL=$INSTALL
USER 1000:1000
EXPOSE 4534
HEALTHCHECK --interval=30s --timeout=10s --start-period=60s --start-interval=2s \
  CMD wget -q -O /dev/null http://127.0.0.1:4534/healthz || exit 1
ENTRYPOINT ["/usr/local/bin/serveur"]

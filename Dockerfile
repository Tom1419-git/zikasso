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
ENV APP_LISTEN=0.0.0.0:4534 PYTHONDONTWRITEBYTECODE=1
USER 1000:1000
EXPOSE 4534
HEALTHCHECK --interval=30s --timeout=10s --start-period=60s --start-interval=2s \
  CMD wget -q -O /dev/null http://127.0.0.1:4534/healthz || exit 1
ENTRYPOINT ["/usr/local/bin/serveur"]

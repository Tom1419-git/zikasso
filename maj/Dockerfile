# zikasso-maj : le programme facultatif derrière le bouton « Mettre à jour ».
# L'outil Docker officiel, cosign pour vérifier la signature, et un script court : maj.sh
FROM docker:29.10.2-cli
RUN apk add --no-cache cosign jq
COPY maj.sh /usr/local/bin/maj
ARG VERSION=
ARG REVISION=
LABEL org.opencontainers.image.title="Zikasso, mise à jour" \
      org.opencontainers.image.description="Programme facultatif derrière le bouton Mettre à jour de Zikasso" \
      org.opencontainers.image.source="https://github.com/Tom1419-git/zikasso" \
      org.opencontainers.image.licenses="MIT" \
      org.opencontainers.image.version="$VERSION" \
      org.opencontainers.image.revision="$REVISION" \
      zikasso.compose="1"
HEALTHCHECK --interval=30s --timeout=5s --start-period=30s --start-interval=2s \
  CMD test -n "$(find /etat/vivant -mmin -2 2>/dev/null)"
ENTRYPOINT ["sh", "/usr/local/bin/maj"]

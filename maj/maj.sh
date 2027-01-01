#!/bin/sh
# Programme facultatif derrière le bouton « Mettre à jour » de Zikasso.
#
# Zikasso dépose un fichier « demande ». Son contenu n'est jamais lu : il veut seulement dire
# « mets la dernière version officielle ». Tout le reste est décidé ici.
# Ordre : télécharger, vérifier la signature, arrêter, sauvegarder, remplacer, contrôler.
# Si quelque chose rate après l'arrêt, l'ancienne version et ses données sont remises.
set -u
umask 077

DEMANDE=/demande ETAT=/etat DATA=/data SAUVE=/sauvegardes PROJET=/projet
JOURNAL=$SAUVE/en-cours
IMAGE=${MAJ_IMAGE:-ghcr.io/tom1419-git/zikasso}
ATTENTE=${MAJ_ATTENTE:-180} # secondes laissées à la nouvelle version pour répondre
PAUSE=${MAJ_PAUSE:-300}     # secondes entre deux demandes
FLUX=https://github.com/Tom1419-git/zikasso/.github/workflows/images.yml
EMETTEUR=https://token.actions.githubusercontent.com
ICI=http://127.0.0.1:4534

dire() { echo "$(date '+%F %T') $*"; }

# etat ETAT [VERSION] [RAISON] : ce que Zikasso affiche.
etat() {
  printf '{"etat":"%s","version":"%s","raison":"%s","le":%s}\n' "$1" "${2:-}" "${3:-}" "$(date +%s)" > "$ETAT/.neuf"
  chmod 644 "$ETAT/.neuf" && mv -f "$ETAT/.neuf" "$ETAT/etat.json"
  dire "$1 ${2:-} ${3:-}"
}
lire_etat() { jq -r ".$1 // empty" "$ETAT/etat.json" 2>/dev/null; }
refuser() { etat refusee "${2:-}" "$1"; return 1; }
oublier_demande() { rm -rf "${DEMANDE:?}/demande"; }

# --- Versions et images --------------------------------------------------------------------------
etiquette() { docker inspect --type "$1" --format "{{index .Config.Labels \"$3\"}}" "$2" 2>/dev/null; }
est_version() { echo "$1" | grep -Eqx '[0-9]{1,6}\.[0-9]{1,6}\.[0-9]{1,6}'; }
plus_recente() { awk -v a="$1" -v b="$2" 'BEGIN { split(a,x,"."); split(b,y,"."); for (i=1;i<=3;i++) if (x[i]+0 != y[i]+0) exit !(x[i]+0 > y[i]+0); exit 1 }'; }
# Garde l'ancienne image sous un nom à elle, pour qu'un nettoyage de Docker ne l'emporte pas.
garder() {
  vieille=$(docker image inspect --format '{{.Id}}' "$2" 2>/dev/null)
  docker tag "$1" "$2" || return 1
  [ -z "$vieille" ] || [ "$vieille" = "$1" ] || docker image rm "$vieille" >/dev/null 2>&1 || true
}

# Télécharge l'image officielle par son empreinte et vérifie qui l'a fabriquée.
# Donne REF (nom@empreinte), NEUVE (identifiant local) et V (version).
obtenir() {
  RAISON=telechargement
  D=$(timeout 120 docker buildx imagetools inspect "$1:latest" --format '{{.Manifest.Digest}}') || return 1
  echo "$D" | grep -Eqx 'sha256:[0-9a-f]{64}' || return 1
  REF=$1@$D
  timeout 1800 docker pull -q "$REF" >/dev/null || return 1
  NEUVE=$(docker image inspect --format '{{.Id}}' "$REF") && V=$(etiquette image "$REF" org.opencontainers.image.version) || return 1
  RAISON=signature
  est_version "$V" || { V=; return 1; }
  # Seul le flux de publication du dépôt officiel, lancé pour cette version précise, est accepté.
  timeout 120 cosign verify "$REF" --certificate-identity "$FLUX@refs/tags/v$V" --certificate-oidc-issuer "$EMETTEUR" >/dev/null || return 1
  # Une version peut demander un compose.yml plus récent : on ne met alors pas à jour à moitié.
  RAISON=compose
  N=$(etiquette image "$REF" zikasso.compose)
  echo "$N" | grep -Eqx '[0-9]{1,4}' && [ "$N" -le "${NIVEAU:-0}" ]
}

# --- Compose ------------------------------------------------------------------------------------
projet() {
  # L'identifiant de ce conteneur, quel que soit son réseau ou son nom d'hôte.
  MOI=$(sed -n 's|.*/containers/\([0-9a-f]\{64\}\)/.*|\1|p' /proc/self/mountinfo | head -n 1)
  [ -n "$MOI" ] || MOI=$(hostname)
  NOM=$(etiquette container "$MOI" com.docker.compose.project)
  DOSSIER=$(etiquette container "$MOI" com.docker.compose.project.working_dir)
  FICHIERS=$(etiquette container "$MOI" com.docker.compose.project.config_files)
}
# Le dossier du projet prend ici le même chemin que sur la machine : Compose garde les mêmes dossiers.
relier() {
  case "$DOSSIER" in /?*) ;; *) return 1 ;; esac
  [ -n "$NOM" ] && [ -n "$FICHIERS" ] || return 1
  [ -e "$DOSSIER" ] || { mkdir -p "$(dirname "$DOSSIER")" && ln -s "$PROJET" "$DOSSIER"; }
}
compose() { COMPOSE_FILE=$FICHIERS COMPOSE_PATH_SEPARATOR=, docker compose -p "$NOM" --project-directory "$DOSSIER" "$@"; }
conteneur() { docker ps -aq --no-trunc --filter "label=com.docker.compose.project=$NOM" --filter "label=com.docker.compose.service=$1" --filter label=com.docker.compose.oneoff=False | head -n 1; }
poser() { docker tag "$1" "$IMAGE:latest" && compose up -d --no-deps --no-build --pull never --force-recreate zikasso; }

comptes() { docker exec "$1" wget -q -T 10 -O - "$ICI/api/auth/status" 2>/dev/null | jq -r .setup 2>/dev/null; }
etat_de() { docker inspect --format '{{.Image}} {{.State.Health.Status}} {{.RestartCount}}' "$1" 2>/dev/null; }
# Vrai si l'image ATTENDUE répond, ne redémarre pas en boucle et retrouve les comptes.
sain() {
  fin=$(($(date +%s) + ATTENTE))
  while [ "$(date +%s)" -lt "$fin" ]; do
    c=$(conteneur zikasso)
    e=$(etat_de "$c")
    [ -z "$e" ] || [ "${e##* }" -lt 3 ] || return 1
    case "$e" in "$ATTENDUE healthy "*)
      sleep 5
      [ "$(etat_de "$c")" = "$e" ] && [ "$(comptes "$c")" = false ]
      return ;;
    esac
    sleep 2
  done
  return 1
}

# --- Sauvegarde, journal et retour ----------------------------------------------------------------
# Le journal survit à une coupure de courant : au retour, on sait quoi remettre.
noter() { printf 'ancienne=%s\nversion=%s\narchive=%s\n' "$ANCIENNE" "$V" "$1" > "$JOURNAL.neuf" && sync && mv -f "$JOURNAL.neuf" "$JOURNAL" && sync; }
journal() { sed -n "s/^$1=//p" "$JOURNAL"; }
ko() { du -sk "$@" 2>/dev/null | awk '{s+=$1} END {print s+0}'; }
libre() { df -Pk "$1" | awk 'NR==2 {print $4}'; }
place() { [ "$(libre "$SAUVE")" -gt $(($(ko "$DATA/app" "$DATA/navidrome") + 200000)) ] && [ "$(libre "$DATA")" -gt $(($(ko "$DATA/app") + 100000)) ]; }
# Le dossier de musique n'est jamais lu ni écrit.
sauvegarder() {
  rm -f "${SAUVE:?}"/*.partiel
  tar -C "$DATA" -czf "$SAUVE/$1.partiel" --exclude navidrome/cache app navidrome && gzip -t < "$SAUVE/$1.partiel" && sync && mv "$SAUVE/$1.partiel" "$SAUVE/$1"
}
# Remet l'ancienne version et, si la nouvelle a pu y toucher, le dossier de Zikasso d'avant.
# Peut être recommencé sans danger s'il est coupé au milieu.
revenir() {
  ANCIENNE=$(journal ancienne) V=$(journal version) archive=$(journal archive)
  c=$(conteneur zikasso); [ -z "$c" ] || docker stop -t 20 "$c" >/dev/null
  if [ -n "$archive" ]; then
    rm -rf "${DATA:?}/.app-remise"
    mkdir "$DATA/.app-remise" && tar -C "$DATA/.app-remise" -xzf "$SAUVE/$archive" app || { etat bloquee "$V" "$1"; return 1; }
    if [ -e "$DATA/app" ]; then rm -rf "${DATA:?}/.app-ratee"; mv "$DATA/app" "$DATA/.app-ratee"; fi
    mv "$DATA/.app-remise/app" "$DATA/app" && rmdir "$DATA/.app-remise" && sync || { etat bloquee "$V" "$1"; return 1; }
  fi
  n=$(conteneur navidrome); [ -z "$n" ] || docker start "$n" >/dev/null
  ATTENDUE=$ANCIENNE
  poser "$ANCIENNE" && sain || { etat bloquee "$V" "$1"; return 1; }
  rm -rf "${DATA:?}/.app-ratee"; rm -f "$JOURNAL"
  etat remise "$V" "$1"
  return 1
}

# --- Une mise à jour -----------------------------------------------------------------------------
dossiers() { jq -r 'sort_by(.c)[] | "\(.c) \(.s)"'; }
mettre_a_jour() {
  relier && prevu=$(compose config --format json) || { dire "compose.yml illisible d'ici (dossier : ${DOSSIER:-inconnu})"; refuser compose; return; }
  c=$(conteneur zikasso); [ -n "$c" ] || { dire "conteneur zikasso introuvable"; refuser compose; return; }
  case $(echo "$prevu" | jq -r '.services.zikasso | if .build then "construite" else .image end') in
    "$IMAGE:latest") ;;
    "$IMAGE":*) refuser figee; return ;;
    *) refuser construite; return ;;
  esac
  # Les réglages lus ici doivent désigner les dossiers déjà utilisés, sinon on ne touche à rien.
  a=$(echo "$prevu" | jq '[.services.zikasso.volumes[] | select(.type=="bind") | {c:.target, s:.source}]' | dossiers)
  b=$(docker inspect --format '{{json .Mounts}}' "$c" | jq '[.[] | select(.Type=="bind") | {c:.Destination, s:.Source}]' | dossiers)
  [ -n "$a" ] && [ "$a" = "$b" ] || { dire "les dossiers de compose.yml ne sont pas ceux en service : lance d'abord docker compose up -d"; refuser compose; return; }

  ANCIENNE=$(docker inspect --format '{{.Image}}' "$c")
  avant=$(etiquette image "$ANCIENNE" org.opencontainers.image.version)
  est_version "$avant" || { refuser construite; return; }
  obtenir "$IMAGE" || { refuser "$RAISON"; return; }
  [ "$V" != "$avant" ] || { refuser ajour "$V"; return; }
  plus_recente "$V" "$avant" || { refuser ancienne; return; }
  [ "$(comptes "$c")" = false ] || { refuser arretee "$V"; return; }
  place || { refuser place "$V"; return; }
  etat encours "$V"

  # À partir d'ici la musique s'arrête, et toute erreur ramène à l'ancienne version.
  garder "$ANCIENNE" zikasso:avant && noter "" || { refuser place "$V"; return; }
  archive=avant-$V-$(date +%Y%m%d-%H%M%S).tar.gz
  n=$(conteneur navidrome)
  docker stop -t 30 "$c" "$n" >/dev/null && sauvegarder "$archive" && noter "$archive" || { revenir sauvegarde; return; }
  docker start "$n" >/dev/null || { revenir demarrage; return; }
  ATTENDUE=$NEUVE
  poser "$REF" && sain || { docker logs --tail 30 "$(conteneur zikasso)" 2>&1 | sed 's/^/  nouvelle version : /'; revenir demarrage; return; }
  rm -f "$JOURNAL"
  etat reussie "$V"
  # Les trois dernières sauvegardes restent.
  ls -1t "$SAUVE"/avant-*.tar.gz | tail -n +4 | while read -r f; do rm -f "$f"; done
}

# Ce programme se remplace ensuite lui-même, jamais pendant le travail : la nouvelle image, vérifiée
# de la même façon, démarre à part, pose le nouveau conteneur, et remet l'ancien s'il ne démarre pas.
se_remplacer() {
  obtenir "$IMAGE-maj" || { dire "zikasso-maj : pas de nouvelle image utilisable ($RAISON)"; return; }
  actuelle=$(docker inspect --format '{{.Image}}' "$MOI")
  plus_recente "$V" "$(etiquette image "$actuelle" org.opencontainers.image.version)" || return
  garder "$actuelle" zikasso-maj:avant || return
  docker run -d --rm --name "$NOM-maj-relais" --network none --security-opt no-new-privileges:true --volumes-from "$MOI" -e MAJ_IMAGE="$IMAGE" \
    "$REF" relais "$NOM" "$DOSSIER" "$FICHIERS" "$REF" >/dev/null && dire "zikasso-maj : passage à la version $V"
}
relais() {
  NOM=$1 DOSSIER=$2 FICHIERS=$3; relier || exit 1
  for image in "$4" zikasso-maj:avant; do
    docker tag "$image" "$IMAGE-maj:latest" && compose up -d --no-deps --no-build --pull never --wait --wait-timeout 60 mise-a-jour && exit 0
  done
  exit 1
}

# --- Démarrage et attente -------------------------------------------------------------------------
if [ "${1:-}" = relais ]; then shift; relais "$@"; fi
projet
while :; do touch "$ETAT/vivant"; chmod 644 "$ETAT/vivant"; sleep 10; done &

if [ -f "$JOURNAL" ]; then
  dire "une mise à jour a été coupée au milieu : retour à l'ancienne version"
  etat encours "$(journal version)"
  if relier; then revenir coupure; else etat bloquee "$(journal version)" coupure; fi
elif [ "$(lire_etat etat)" = encours ]; then
  # Coupée avant l'arrêt de la musique, ou juste après la réussite.
  v=$(lire_etat version)
  if [ -n "$v" ] && [ "$(etiquette container "$(conteneur zikasso)" org.opencontainers.image.version)" = "$v" ]; then etat reussie "$v"; else refuser coupure "$v"; fi
fi
# Une demande restée là pendant une coupure n'est plus voulue.
oublier_demande
dire "prêt"

while :; do
  if [ -L "$DEMANDE/demande" ] || [ -e "$DEMANDE/demande" ]; then
    le=$(lire_etat le)
    if [ -f "$DEMANDE/demande" ] && [ ! -L "$DEMANDE/demande" ] && [ ! -f "$JOURNAL" ] && [ $(($(date +%s) - ${le:-0})) -ge "$PAUSE" ]; then
      etat encours; oublier_demande
      mettre_a_jour && se_remplacer
    else dire "demande ignorée"; fi
    oublier_demande
  fi
  sleep 2
done

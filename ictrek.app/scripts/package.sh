#!/usr/bin/env bash
set -euo pipefail

APP_NAME="v_scheduler"
APP_ID="com.ictrek.v-scheduler"
ROUTER_PAGE_ID="v-scheduler"
ROUTER_IFRAME_SRC="./app/com.ictrek.v-scheduler/"
ROUTER_HASH_PATH="#/app/app-drawer/com.ictrek.v-scheduler/v-scheduler"
FRONTEND_BASE_PATH="/app/com.ictrek.v-scheduler"
FEISHU_CONFIG_FILE="${FEISHU_CONFIG_FILE:-${HOME}/.feishu.components.json}"
FEISHU_FALLBACK_CONFIG_FILE="${FEISHU_FALLBACK_CONFIG_FILE:-${HOME}/.feishu.json}"

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SRC_DIR="${ROOT_DIR}/src"
DIST_DIR="${ROOT_DIR}/dist"
STAGE_DIR="${DIST_DIR}/staging"
PACKAGE_ROOT="${DIST_DIR}/package-root"
VERSION_FILE="${ROOT_DIR}/VERSION"
LOCK_DIR="${DIST_DIR}/.package.lock"

usage() {
  cat <<'EOF'
Usage:
  ./scripts/package.sh

Builds one VOS app tarball for all supported Docker Compose profiles.
Pull mode only: the package contains app.tar.gz, image names are rendered
into app.tar.gz/.env, and no Docker image archive is embedded.
EOF
}

log() { echo "[INFO] $*"; }
err() { echo "[ERROR] $*" >&2; }
die() { err "$*"; exit 1; }

require_cmd() {
  command -v "$1" >/dev/null 2>&1 || die "missing command: $1"
}

acquire_lock() {
  while ! mkdir "$LOCK_DIR" 2>/dev/null; do
    sleep 1
  done
  trap 'rm -rf "$LOCK_DIR"' EXIT
}

read_version() {
  [[ -f "$VERSION_FILE" ]] || echo "0.0.0" > "$VERSION_FILE"
  tr -d '[:space:]' < "$VERSION_FILE"
}

package_tool() {
  CARGO_TARGET_DIR="${PACKAGE_TOOLS_TARGET_DIR:-${DIST_DIR}/package-tools}" \
    cargo run --quiet --locked --manifest-path "${ROOT_DIR}/tools/package-tools/Cargo.toml" -- "$@"
}

render_text_file() {
  package_tool render "$1" "$2" "$APP_VERSION"
}

render_compose_file() {
  package_tool render "$1" "$2" "$APP_VERSION" "$3"
}

verify_package() {
  local package_path="$1"
  local app_tarball="$2"
  local app_listing
  local package_listing
  local package_text
  local routers_text
  local compose_text
  local sidebar_route
  log "Verify app.tar.gz contents"
  app_listing="$(tar tzf "$app_tarball")"
  package_listing="$(tar tf "$package_path")"
  printf '%s\n' "$app_listing" | grep -qx "manifest.yml"
  printf '%s\n' "$app_listing" | grep -qx "README.zh-CN.md"
  printf '%s\n' "$app_listing" | grep -qx "icon.png"
  printf '%s\n' "$package_listing" | grep -qx "app.tar.gz"
  [[ "$package_listing" == "app.tar.gz" ]] || die "outer tar must contain exactly app.tar.gz"
  package_text="$(printf '%s\n' "$app_listing" | while IFS= read -r file; do [[ "$file" == */ || "$file" == "icon.png" ]] && continue; tar xOf "$app_tarball" "$file"; printf '\n'; done)"
  if printf '%s' "$package_text" | grep -q '__[A-Z0-9_]\+__'; then
    die "unrendered placeholder remains"
  fi
  package_tool verify-manifest "$app_tarball" "$FRONTEND_BASE_PATH"
  compose_text="$(tar xOf "$app_tarball" docker-compose.yml)"
  package_tool verify-images "$app_tarball"
  if ! grep -Fq 'HeaderRegexp(`Sec-Fetch-Dest`, `document`)' <<< "$compose_text"; then
    die "docker-compose.yml must redirect top-level document opens to VOS hash route"
  fi
  if ! grep -Fq "${ROUTER_HASH_PATH}" <<< "$compose_text"; then
    die "docker-compose.yml redirect must target ${ROUTER_HASH_PATH}"
  fi
  if ! tar xOf "$app_tarball" manifest.yml | grep -q '^oauth2:'; then
    die "manifest.yml must declare the existing VOS OAuth2 login bridge"
  fi
  routers_text="$(tar xOf "$app_tarball" routers.yml)"
  if printf '%s\n' "$routers_text" | grep -q 'kind:[[:space:]]*group'; then
    die "V-Scheduler pages must be siblings in the generated VOS application group"
  fi
  if printf '%s\n' "$routers_text" | grep -q '^[[:space:]]*icon:'; then
    : # Group/page icons are part of current VOS navigation specification.
  fi
  if ! printf '%s\n' "$routers_text" | grep -Eq "^[[:space:]]*- id: ${ROUTER_PAGE_ID}$"; then
    die "routers.yml must declare sidebar page id ${ROUTER_PAGE_ID}"
  fi
  if ! printf '%s\n' "$routers_text" | grep -Fq "iframe-src: ${ROUTER_IFRAME_SRC}"; then
    die "routers.yml sidebar iframe-src must be ${ROUTER_IFRAME_SRC}"
  fi
  if printf '%s\n' "$routers_text" | grep -Eq 'iframe-src:[[:space:]]*https?://'; then
    die "routers.yml iframe-src must use a VOS same-origin app path"
  fi
  if ! printf '%s\n' "$routers_text" | grep -q 'entry-point:[[:space:]]*true'; then
    die "routers.yml sidebar page must declare entry-point: true"
  fi
  if ! printf '%s\n' "$routers_text" | grep -Fxq 'router-type: structured'; then
    die "routers.yml must place sidebar pages in the VOS application group"
  fi
  for page in overview models inference playground model-hub image-hub resources auto nodes logs api; do
    if ! printf '%s\n' "$routers_text" | grep -Fq "iframe-src: ${ROUTER_IFRAME_SRC}?v=${APP_VERSION}&page=${page}"; then
      die "routers.yml is missing the VOS entry for ${page}"
    fi
  done
  if ! printf '%s\n' "$routers_text" | grep -q 'embed:[[:space:]]*true'; then
    die "routers.yml must declare embed: true for sidebar iframe"
  fi
  sidebar_route="${ROUTER_HASH_PATH}"
  log "VOS sidebar route: ${sidebar_route}"
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --image-source)
      [[ "${2:-}" == "pull" ]] || die "only pull mode is supported"
      shift 2
      ;;
    --platform|--profile)
      die "platform/profile is selected during VOS install; package.sh creates one tarball for all profiles"
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      die "unknown argument: $1"
      ;;
  esac
done

require_cmd cargo
require_cmd tar
mkdir -p "$DIST_DIR"
acquire_lock

if [[ -n "${PACKAGE_VERSION:-}" ]]; then
  [[ "$PACKAGE_VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "invalid PACKAGE_VERSION: $PACKAGE_VERSION"
  APP_VERSION="$PACKAGE_VERSION"
else
  APP_VERSION="$(read_version)"
fi
[[ "$APP_VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "invalid VERSION: $APP_VERSION"
log "Package version: ${APP_VERSION}"
log "Image source: pull"

rm -rf "$STAGE_DIR"
mkdir -p "$STAGE_DIR"

ENV_FILE="${STAGE_DIR}/.env"
package_tool resolve-images "$ENV_FILE" "$FEISHU_CONFIG_FILE" "$FEISHU_FALLBACK_CONFIG_FILE"

for file in manifest.yml configs.yml routers.yml; do
  if [[ -f "${SRC_DIR}/${file}" ]]; then
    render_text_file "${SRC_DIR}/${file}" "${STAGE_DIR}/${file}"
  fi
done
package_tool "${STAGE_DIR}/manifest.yml" --repositories "${ROOT_DIR}/dependency-releases.json"
cp "${SRC_DIR}/icon.png" "${STAGE_DIR}/icon.png"
render_text_file "${SRC_DIR}/README.zh-CN.md" "${STAGE_DIR}/README.zh-CN.md"
if [[ -f "${SRC_DIR}/README.en.md" ]]; then
  render_text_file "${SRC_DIR}/README.en.md" "${STAGE_DIR}/README.en.md"
fi
render_compose_file "${SRC_DIR}/docker-compose.yml" "${STAGE_DIR}/docker-compose.yml" "$ENV_FILE"
for project in etcd postgres-ha haproxy temporal keepalived scheduler-app-backend; do
  mkdir -p "${STAGE_DIR}/projects/$project"
  render_text_file "${SRC_DIR}/projects/$project/docker-compose.yml" "${STAGE_DIR}/projects/$project/docker-compose.yml"
done

APP_TARBALL="${DIST_DIR}/app.tar.gz"
PACKAGE_NAME="${APP_NAME}_${APP_VERSION}_pull.tar"
PACKAGE_PATH="${DIST_DIR}/${PACKAGE_NAME}"

rm -rf "$PACKAGE_ROOT"
mkdir -p "$PACKAGE_ROOT"
TAR_FILES=(.env manifest.yml docker-compose.yml configs.yml routers.yml icon.png README.zh-CN.md projects)
[[ -f "${STAGE_DIR}/README.en.md" ]] && TAR_FILES+=(README.en.md)
render_text_file "${SRC_DIR}/README.zh-TW.md" "${STAGE_DIR}/README.zh-TW.md"
TAR_FILES+=(README.zh-TW.md)
tar czf "$APP_TARBALL" -C "$STAGE_DIR" "${TAR_FILES[@]}"
cp "$APP_TARBALL" "${PACKAGE_ROOT}/app.tar.gz"
tar cf "$PACKAGE_PATH" -C "$PACKAGE_ROOT" app.tar.gz
verify_package "$PACKAGE_PATH" "$APP_TARBALL"

log "Done: ${PACKAGE_PATH}"

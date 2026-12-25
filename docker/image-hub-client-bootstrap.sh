#!/usr/bin/env bash
set -euo pipefail

base=${IH_DOWNLOAD_BASE:-__IMAGE_HUB_CLIENT_BASE__}
[[ -n "$base" ]] || { echo 'Image Hub client download URL is missing.' >&2; exit 2; }
if [[ ${1:-} == list ]]; then
  exec docker image ls --no-trunc
fi
case "$(uname -s):$(uname -m)" in
  Linux:x86_64) platform=linux-amd64 ;;
  Linux:aarch64|Linux:arm64) platform=linux-arm64 ;;
  Darwin:x86_64) platform=darwin-amd64 ;;
  Darwin:arm64) platform=darwin-arm64 ;;
  *) echo 'Image Hub client is available for amd64 and arm64 on Linux and macOS.' >&2; exit 4 ;;
esac

client="image-hub-client-$platform"
directory="$(mktemp -d)"
control="$directory/control"
cleanup() {
  if [[ -S "$control" ]]; then
    ssh -S "$control" -O exit "$target" >/dev/null 2>&1 || true
  fi
  rm -rf -- "$directory"
}
trap cleanup EXIT
case "$base" in
  http://*|https://*) ;;
  *) echo 'Image Hub download URL must use HTTP or HTTPS.' >&2; exit 2 ;;
esac
curl -k -fsS "${base%/}/clients/$client.sha256" -o "$directory/$client.sha256"
curl -k -fsS "${base%/}/clients/$client" -o "$directory/$client"
read -r checksum filename remainder < "$directory/$client.sha256"
[[ "$checksum" =~ ^[a-f0-9]{64}$ && "$filename" == "$client" && -z "$remainder" ]] ||
  { echo 'Image Hub client checksum file is invalid.' >&2; exit 4; }
printf '%s  %s\n' "$checksum" "$client" > "$directory/$client.sha256"
(
  cd "$directory"
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum --check --status "$client.sha256"
  else
    shasum -a 256 --check --status "$client.sha256"
  fi
) || { echo 'Image Hub client checksum verification failed.' >&2; exit 4; }
chmod +x "$directory/$client"
if [[ ${1:-} == --via-ssh ]]; then
  target=${IH_SSH_TARGET:-${2:-}}
  [[ "$target" =~ ^[a-zA-Z0-9_][a-zA-Z0-9._@:-]*$ && ${3:-} == --ih-addr && ${4:-} =~ ^127[.]0[.]0[.]1:([0-9]{1,5})$ ]] ||
    { echo 'Use --via-ssh [user@]host --ih-addr 127.0.0.1:PORT' >&2; exit 2; }
  port=${BASH_REMATCH[1]}
  shift 4
  local_port=$((20000 + RANDOM))
  ssh -n -fNT -M -S "$control" -o ExitOnForwardFailure=yes -o ConnectTimeout=12 \
    -o ServerAliveInterval=30 -L "127.0.0.1:$local_port:127.0.0.1:$port" "$target"
  set -- --ih-addr "127.0.0.1:$local_port" "$@"
fi
if [[ ${1:-} == --ih-addr ]]; then
  curl --noproxy '*' -fsS --max-time 10 -o /dev/null "http://$2/v2/" ||
    { echo '仓库不可达。仅监听本机时请用 --via-ssh 或在镜像仓库选择来源节点导入。Registry unreachable. Use --via-ssh or import from a registered SSH node.' >&2; exit 3; }
fi
"$directory/$client" "$@"

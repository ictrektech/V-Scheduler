#!/usr/bin/env bash
set -euo pipefail

base=${IH_DOWNLOAD_BASE:-__IMAGE_HUB_CLIENT_BASE__}
[[ -n "$base" ]] || { echo 'Image Hub client download URL is missing.' >&2; exit 2; }
case "$(uname -s):$(uname -m)" in
  Linux:x86_64) platform=linux-amd64 ;;
  Linux:aarch64|Linux:arm64) platform=linux-arm64 ;;
  Darwin:x86_64) platform=darwin-amd64 ;;
  Darwin:arm64) platform=darwin-arm64 ;;
  *) echo 'Image Hub client is available for amd64 and arm64 on Linux and macOS.' >&2; exit 4 ;;
esac

client="image-hub-client-$platform"
directory="$(mktemp -d)"
trap 'rm -rf -- "$directory"' EXIT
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
"$directory/$client" "$@"

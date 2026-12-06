#!/usr/bin/env bash
# Installs Syft for this machine's architecture, checked against its SHA-256: CI checks with it that scanners see what
# the images are made of, and makes the SBOMs of the images it attests.
#
#   scripts/install-syft.sh <directory on PATH>
set -euo pipefail
version=1.57.2
bin=$1
case "$(uname -m)" in
  x86_64) arch=amd64 sha=ad92bd3ec1b94a3df01d4d0aec199afa9c42b72e86da436ff5f837914d32706b ;;
  aarch64) arch=arm64 sha=8efe605309c98798e1ee0cffdcf8c05ca26819b4cd44c0b03650f1e963e9bdb6 ;;
  *) echo "Unsupported architecture: $(uname -m)" >&2; exit 1 ;;
esac
tmp=$(mktemp -d)
trap 'rm -rf "${tmp}"' EXIT
curl -fsSL -o "${tmp}/syft.tar.gz" \
  "https://github.com/anchore/syft/releases/download/v${version}/syft_${version}_linux_${arch}.tar.gz"
echo "${sha}  ${tmp}/syft.tar.gz" | sha256sum -c --quiet
mkdir -p "${bin}"
tar -xzf "${tmp}/syft.tar.gz" -C "${bin}" syft

#!/usr/bin/env bash
# Installs the release binaries of cargo-deny (CI's dependency checks) and git-cliff (the release's changelog) for
# x86_64, each checked against its SHA-256, the one the project publishes next to it.
#
#   scripts/install-ci-tools.sh <directory on PATH>
set -euo pipefail
deny_version=0.22.3
deny_sha=f035cdae94653ba549241b4ef9e442b35649e9f7f5c1ee462381571763a9ff8c
cliff_version=2.14.2
cliff_sha=fa21e2fc70046fcfd0e43e5e4613873ab799aff3d9dc8559c00d31b270e417d0
bin=$1
[[ $(uname -m) == x86_64 ]] || { echo "Unsupported architecture: $(uname -m)" >&2; exit 1; }
tmp=$(mktemp -d)
trap 'rm -rf "${tmp}"' EXIT
deny=cargo-deny-${deny_version}-x86_64-unknown-linux-musl
curl -fsSL -o "${tmp}/deny.tar.gz" \
  "https://github.com/EmbarkStudios/cargo-deny/releases/download/${deny_version}/${deny}.tar.gz"
echo "${deny_sha}  ${tmp}/deny.tar.gz" | sha256sum -c --quiet
curl -fsSL -o "${tmp}/cliff.tar.gz" \
  "https://github.com/orhun/git-cliff/releases/download/v${cliff_version}/git-cliff-${cliff_version}-x86_64-unknown-linux-musl.tar.gz"
echo "${cliff_sha}  ${tmp}/cliff.tar.gz" | sha256sum -c --quiet
mkdir -p "${bin}"
tar -xzf "${tmp}/deny.tar.gz" -C "${bin}" --strip-components=1 "${deny}/cargo-deny"
tar -xzf "${tmp}/cliff.tar.gz" -C "${bin}" --strip-components=1 "git-cliff-${cliff_version}/git-cliff"

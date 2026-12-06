#!/usr/bin/env bash
# Installs zig, cargo-zigbuild and cargo-auditable for this machine's architecture, each checked against its SHA-256:
# in the Dockerfile's glibc stage and on CI's runners, so both build with the same versions.
#
#   scripts/install-zig.sh <directory for zig> <directory on PATH>
set -euo pipefail
zig_version=0.17.1
zigbuild_version=0.24.1
auditable_version=0.7.8
zig_dir=$1 bin=$2
arch=$(uname -m)
case "${arch}" in
  x86_64) zig_sha=3581863e3cbcfd0fce0efc682ce7e9e93da96668a977791d356a26d2a7e9b17a
    zigbuild_sha=32581c8e13f27a807bb244aaaac870522f5b51263c766cf77b1a99771ce9fa5c
    auditable_sha=b45933cd4e6ad7be0b70bf62de81efd7ff33c6d254bfba059137aa0a6a9b6783 ;;
  aarch64) zig_sha=a1546d5646eb184437918d6635ca6b762a0e889eac09cef720ee7a1ed3fe7795
    zigbuild_sha=70bb4c9cc71a6d16211b9079996e3cd588671053312adeff4d043499ed887601
    auditable_sha=a5c316bafde3585b85c55c568dbb9153f144f7dbbaa6c663c2a9037e3df66fe9 ;;
  *) echo "Unsupported architecture: ${arch}" >&2; exit 1 ;;
esac
tmp=$(mktemp -d)
trap 'rm -rf "${tmp}"' EXIT
curl -fsSL -o "${tmp}/zig.tar.xz" "https://ziglang.org/download/${zig_version}/zig-${arch}-linux-${zig_version}.tar.xz"
echo "${zig_sha}  ${tmp}/zig.tar.xz" | sha256sum -c --quiet
zigbuild_url=https://github.com/rust-cross/cargo-zigbuild/releases/download/v${zigbuild_version}
curl -fsSL -o "${tmp}/zigbuild.tar.xz" "${zigbuild_url}/cargo-zigbuild-${arch}-unknown-linux-gnu.tar.xz"
echo "${zigbuild_sha}  ${tmp}/zigbuild.tar.xz" | sha256sum -c --quiet
auditable_url=https://github.com/rust-secure-code/cargo-auditable/releases/download/v${auditable_version}
curl -fsSL -o "${tmp}/auditable.tar.xz" "${auditable_url}/cargo-auditable-${arch}-unknown-linux-gnu.tar.xz"
echo "${auditable_sha}  ${tmp}/auditable.tar.xz" | sha256sum -c --quiet
mkdir -p "${zig_dir}" "${bin}"
tar -xJf "${tmp}/zig.tar.xz" -C "${zig_dir}" --strip-components=1
ln -sf "${zig_dir}/zig" "${bin}/zig"
tar -xJf "${tmp}/zigbuild.tar.xz" -C "${bin}" --strip-components=1 \
  "cargo-zigbuild-${arch}-unknown-linux-gnu/cargo-zigbuild"
tar -xJf "${tmp}/auditable.tar.xz" -C "${bin}" --strip-components=1 \
  "cargo-auditable-${arch}-unknown-linux-gnu/cargo-auditable"

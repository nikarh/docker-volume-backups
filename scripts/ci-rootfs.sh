#!/usr/bin/env bash
# Lays out the files of one image for Dockerfile.ci in ci-rootfs/<amd64|arm64>-<gnu|musl>/: the binary, and /scratch
# (mode 1777).
#
#   scripts/ci-rootfs.sh <binary> <x86_64|aarch64> <gnu|musl>
set -euo pipefail
binary=$1 arch=$2 variant=$3
case "${arch}" in
  x86_64) platform=amd64 ;;
  aarch64) platform=arm64 ;;
  *) echo "unknown architecture: ${arch}" >&2; exit 2 ;;
esac
[[ ${variant} == gnu || ${variant} == musl ]] || { echo "unknown variant: ${variant}" >&2; exit 2; }
root=$(dirname "$0")/../ci-rootfs/${platform}-${variant}
rm -rf "${root}"
mkdir -p "${root}"
install -m 0755 "${binary}" "${root}/docker-volume-backups"
# Mount point for SCRATCH_DIR. A new named volume mounted here copies this mode, so it is writable whichever user the
# container runs as.
mkdir -m 1777 "${root}/scratch"

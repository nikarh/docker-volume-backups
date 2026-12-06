#!/usr/bin/env bash
# Builds the binary of one image variant for this machine's architecture with cargo-zigbuild (on CI's runners, from
# their build cache), checks it and lays out the image's files in ci-rootfs/<variant>/ for Dockerfile.ci:
#
#   gnu   linked against glibc 2.28 (it runs on any glibc from 2.28 on): no newer glibc symbol, and no library but
#         glibc's own, which Dockerfile.ci copies from Debian.
#   musl  static, with mimalloc in place of musl's allocator.
#
# OpenSSL (vendored by ssh2), libssh2, zlib, zstd and xz are compiled in statically in both. Both embed the list of
# crates they're built from (cargo-auditable), which scanners (cargo audit bin, Syft, Trivy, Grype) read. The Dockerfile
# builds the same from source.
#
#   scripts/build.sh <gnu|musl>
set -euo pipefail
variant=$1
arch=$(uname -m)
cd "$(dirname "$0")/.."
export LIBZ_SYS_STATIC=1 LZMA_API_STATIC=1 OPENSSL_STATIC=1 LC_ALL=C
target=${arch}-unknown-linux-${variant}
case "${variant}" in
  gnu) zig_target=${target}.2.28 ;;
  musl) zig_target=${target} ;;
  *) echo "unknown variant: ${variant}" >&2; exit 2 ;;
esac
rustup target add "${target}" > /dev/null
cargo auditable zigbuild --locked --release --target "${zig_target}"
binary=target/${target}/release/docker-volume-backups

fail() { echo "${binary}: $1" >&2; exit 1; }
readelf -SW "${binary}" | grep -q ' \.dep-v0 ' || fail "has no dependency list"
needed=$(readelf -dW "${binary}" | sed -n 's/.*(NEEDED).*\[\(.*\)\]$/\1/p')
if [[ ${variant} == gnu ]]; then
  newest=$(objdump -T "${binary}" | grep -o 'GLIBC_[0-9.]*' | sort -uV | tail -n 1)
  [[ $(printf '%s\n' "${newest}" GLIBC_2.28 | sort -V | tail -n 1) == GLIBC_2.28 ]] \
    || fail "needs ${newest}, newer than glibc 2.28"
  # Only what Dockerfile.ci copies: a library found on the build machine would be missing where it runs.
  # The loader may be listed too: that is the loader itself, already loaded.
  unexpected=$(grep -Evx 'libc\.so\.6|libpthread\.so\.0|libdl\.so\.2|ld-linux-(x86-64|aarch64)\.so\.[12]' \
    <<< "${needed}" || true)
  [[ -z ${unexpected} ]] || fail "links libraries the image doesn't have: ${unexpected//$'\n'/ }"
else
  ! readelf -lW "${binary}" | grep -q INTERP || fail "not static: it asks for a loader"
  [[ -z ${needed} ]] || fail "not static: it links ${needed//$'\n'/ }"
  # Stripped, so by the messages it has rather than by its symbols.
  grep -qa 'mimalloc: ' "${binary}" || fail "has no mimalloc"
fi

root=ci-rootfs/${variant}
rm -rf "${root}"
mkdir -p "${root}"
install -m 0755 "${binary}" "${root}/docker-volume-backups"
# Mount point for SCRATCH_DIR. A new named volume mounted here copies this mode, so it is writable whichever user the
# container runs as.
mkdir -m 1777 "${root}/scratch"

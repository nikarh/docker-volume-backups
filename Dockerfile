# VARIANT=gnu (the default): the binary linked against glibc (2.28 or newer), with glibc's loader and the libraries
# it needs from Debian, and nothing else. VARIANT=musl: a static musl binary alone, with mimalloc in place of musl's
# allocator (which is slow and keeps the memory a backup frees).
#
# OpenSSL (vendored by ssh2), libssh2, zlib, zstd and xz are compiled in statically in both, so the glibc image holds
# only glibc's own libraries.
ARG VARIANT=gnu

# A static musl binary, built natively for each target platform.
FROM rust:1.95.0-alpine AS build-musl

WORKDIR /src

ENV LIBZ_SYS_STATIC=1 \
  LZMA_API_STATIC=1 \
  OPENSSL_STATIC=1

RUN apk add --no-cache build-base cmake perl pkgconf

COPY . .

RUN set -eux; \
  cargo build --locked --release; \
  mkdir -p /rootfs; \
  cp target/release/docker-volume-backups /rootfs/; \
  # Static: no program interpreter (loader) to ask for.
  ! readelf -l /rootfs/docker-volume-backups | grep -q INTERP; \
  # Mount point for SCRATCH_DIR. A new named volume mounted here copies this
  # mode, so it is writable whichever user the container runs as.
  mkdir -m 1777 /rootfs/scratch; \
  chroot /rootfs /docker-volume-backups --version

# Linked against glibc 2.28 by cargo-zigbuild (zig links against that version's symbols, so the binary runs on any
# glibc from 2.28 on), built natively for each target platform. Debian's loader and the libraries the binary needs go
# along, at the paths the loader looks in.
FROM rust:1.95.0-slim-trixie AS build-gnu

ARG ZIG_VERSION=0.17.1
ARG CARGO_ZIGBUILD_VERSION=0.24.1

# gcc for the build scripts (they run here), perl and make for OpenSSL's build.
RUN apt-get update \
  && apt-get install -y --no-install-recommends ca-certificates curl gcc libc6-dev make perl xz-utils \
  && rm -rf /var/lib/apt/lists/*

RUN set -eux; \
  arch="$(uname -m)"; \
  case "$arch" in \
    x86_64) zig_sha=3581863e3cbcfd0fce0efc682ce7e9e93da96668a977791d356a26d2a7e9b17a; \
      zigbuild_sha=32581c8e13f27a807bb244aaaac870522f5b51263c766cf77b1a99771ce9fa5c ;; \
    aarch64) zig_sha=a1546d5646eb184437918d6635ca6b762a0e889eac09cef720ee7a1ed3fe7795; \
      zigbuild_sha=70bb4c9cc71a6d16211b9079996e3cd588671053312adeff4d043499ed887601 ;; \
    *) echo "Unsupported architecture: $arch" >&2; exit 1 ;; \
  esac; \
  curl -fsSL -o /tmp/zig.tar.xz "https://ziglang.org/download/$ZIG_VERSION/zig-$arch-linux-$ZIG_VERSION.tar.xz"; \
  echo "$zig_sha  /tmp/zig.tar.xz" | sha256sum -c; \
  mkdir /opt/zig; \
  tar -xJf /tmp/zig.tar.xz -C /opt/zig --strip-components=1; \
  ln -s /opt/zig/zig /usr/local/bin/zig; \
  curl -fsSL -o /tmp/zigbuild.tar.xz \
    "https://github.com/rust-cross/cargo-zigbuild/releases/download/v$CARGO_ZIGBUILD_VERSION/cargo-zigbuild-$arch-unknown-linux-gnu.tar.xz"; \
  echo "$zigbuild_sha  /tmp/zigbuild.tar.xz" | sha256sum -c; \
  tar -xJf /tmp/zigbuild.tar.xz -C /usr/local/cargo/bin --strip-components=1 \
    "cargo-zigbuild-$arch-unknown-linux-gnu/cargo-zigbuild"; \
  rm /tmp/zig.tar.xz /tmp/zigbuild.tar.xz

WORKDIR /src

ENV LIBZ_SYS_STATIC=1 \
  LZMA_API_STATIC=1 \
  OPENSSL_STATIC=1

COPY . .

RUN set -eux; \
  target="$(uname -m)-unknown-linux-gnu"; \
  cargo zigbuild --locked --release --target "$target.2.28"; \
  mkdir -p /rootfs; \
  cp "target/$target/release/docker-volume-backups" /rootfs/; \
  ldd /rootfs/docker-volume-backups | grep -q 'libc\.so\.6'; \
  # No glibc symbol newer than 2.28, so it runs on any glibc from 2.28 on.
  newest="$(objdump -T /rootfs/docker-volume-backups | grep -o 'GLIBC_[0-9.]*' | sort -uV | tail -n 1)"; \
  test "$(printf '%s\n' "$newest" GLIBC_2.28 | sort -V | tail -n 1)" = GLIBC_2.28; \
  # Only glibc's own libraries are linked: a library found on the build machine would be missing where it runs.
  ! readelf -d /rootfs/docker-volume-backups | awk '$2 == "(NEEDED)" {print $5}' | tr -d '[]' \
    | grep -Ev '^(libc|libm|libpthread|libdl|librt)\.so\.[0-9]+$|^ld-linux'; \
  # What ldd lists: the loader (a path of its own) and the libraries it resolves.
  for lib in $(ldd /rootfs/docker-volume-backups | awk '$2 == "=>" {print $3} $1 ~ /^\// {print $1}'); do \
    cp -L --parents "$lib" /rootfs/; \
  done; \
  mkdir -m 1777 /rootfs/scratch; \
  chroot /rootfs /docker-volume-backups --version

# Copying the directory's contents keeps the mode of /scratch, which
# copying /scratch itself would not.
FROM scratch AS musl
COPY --from=build-musl /rootfs/ /

FROM scratch AS gnu
COPY --from=build-gnu /rootfs/ /

FROM ${VARIANT}
USER 65532:65532
ENTRYPOINT ["/docker-volume-backups"]
CMD ["schedule"]

# VARIANT=gnu (the default): the binary linked against glibc (2.28 or newer), with glibc's loader and the libraries
# it needs from Debian, and nothing else. VARIANT=musl: a static musl binary alone, with mimalloc in place of musl's
# allocator (which is slow and keeps the memory a backup frees).
#
# OpenSSL (vendored by ssh2), libssh2, zlib, zstd and xz are compiled in statically in both, so the glibc image holds
# only glibc's own libraries.
ARG VARIANT=gnu

# A static musl binary, built natively for each target platform.
FROM rust:1.100.1-alpine AS build-musl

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
FROM rust:1.100.1-slim-trixie AS build-gnu

# gcc for the build scripts (they run here), perl and make for OpenSSL's build.
RUN apt-get update \
  && apt-get install -y --no-install-recommends ca-certificates curl gcc libc6-dev make perl xz-utils \
  && rm -rf /var/lib/apt/lists/*

# zig and cargo-zigbuild, the versions CI's runners build with.
COPY scripts/install-zig.sh /tmp/install-zig.sh
RUN /tmp/install-zig.sh /opt/zig /usr/local/bin && rm /tmp/install-zig.sh

WORKDIR /src

ENV LIBZ_SYS_STATIC=1 \
  LZMA_API_STATIC=1 \
  OPENSSL_STATIC=1

COPY . .

RUN set -eux; \
  target="$(uname -m)-unknown-linux-gnu"; \
  cargo auditable zigbuild --locked --release --target "$target.2.28"; \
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

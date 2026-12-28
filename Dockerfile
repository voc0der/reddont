# The compiler runs on the building machine's own platform and compiles for the
# image's, since a compiler emulated for another platform takes many times longer.
# Its Debian release has to match the final image's, whose C library the program uses.
FROM --platform=$BUILDPLATFORM rust:1-slim-trixie AS build
ARG TARGETARCH
WORKDIR /build
RUN case "$TARGETARCH" in \
      amd64) target=x86_64-unknown-linux-gnu compiler=gcc-x86-64-linux-gnu ;; \
      arm64) target=aarch64-unknown-linux-gnu compiler=gcc-aarch64-linux-gnu ;; \
      *) echo "reddont is built for amd64 and arm64, not $TARGETARCH." >&2; exit 1 ;; \
    esac \
    && apt-get update && apt-get install -y "$compiler" && rm -rf /var/lib/apt/lists/* \
    && rustup target add "$target" && echo "$target" >/target
# Lists the crates in the program itself, where the image scans look for them.
RUN cargo install --locked cargo-auditable --version '^0.7'
ENV CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=x86_64-linux-gnu-gcc
ENV CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc

# The dependencies on their own, with an empty program, so that a change to
# reddont's code doesn't compile them again.
COPY Cargo.toml Cargo.lock ./
COPY dev/test-coverage/Cargo.toml dev/test-coverage/
RUN mkdir src dev/test-coverage/src && touch src/lib.rs \
    && echo 'fn main() {}' | tee src/main.rs >dev/test-coverage/src/main.rs \
    && cargo auditable build --release --locked --target "$(cat /target)"

COPY src src
RUN touch src/main.rs src/lib.rs \
    && cargo auditable build --release --locked --target "$(cat /target)" \
    && cp "target/$(cat /target)/release/reddont" /reddont

FROM debian:trixie-slim

# This folder is from when reddont ran on Bun. Instances mount their stylesheets
# into its src/public, so it stays.
WORKDIR /home/bun/app
COPY LICENSE NOTICE ./
COPY src/public src/public
COPY src/assets src/assets
COPY src/vendor src/vendor
COPY --from=build /reddont ./

# Create a directory for data
RUN mkdir -p /data

# Set default PUID and PGID
ENV PUID=1000
ENV PGID=1000

# The base image is rebuilt only now and then, so take Debian's security
# updates when this image is built. The entrypoint drops privileges with
# util-linux's setpriv, part of every Debian image, rather than gosu, a Go binary
# that only a Debian rebuild would move to a newer Go.
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get upgrade -y && rm -rf /var/lib/apt/lists/*

# Add entrypoint script for handling dynamic PUID/PGID
COPY --chmod=755 entrypoint.sh /usr/local/bin/entrypoint.sh

# The entrypoint needs root only to create the PUID/PGID user and give it /data
# and the app, then runs the command as that user.
# nosemgrep: dockerfile.security.missing-user-entrypoint.missing-user-entrypoint
ENTRYPOINT ["/usr/local/bin/entrypoint.sh"]

# Privileges are dropped by the entrypoint before this command runs.
# nosemgrep: dockerfile.security.missing-user.missing-user
CMD ["./reddont"]

# What the native application is built, tested and tried out in: Rust, the development files
# of GTK 4 and libadwaita as Ubuntu 24.04 ships them (GTK 4.14, libadwaita 1.5), and a virtual
# display with software OpenGL for looking at the running application on a machine without one.
#
#   docker build -t blockwright-native native/
#   docker run --rm -v "$PWD:/src" -w /src/native blockwright-native cargo test
FROM ubuntu:24.04

ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
      build-essential ca-certificates curl pkg-config \
      libgtk-4-dev libadwaita-1-dev desktop-file-utils appstream \
      xvfb xauth dbus-x11 xdotool imagemagick \
      libgl1-mesa-dri libegl1 libgles2 \
      adwaita-icon-theme librsvg2-common fonts-cantarell fonts-dejavu-core \
    && rm -rf /var/lib/apt/lists/*

ENV RUSTUP_HOME=/usr/local/rustup CARGO_HOME=/usr/local/cargo PATH=/usr/local/cargo/bin:$PATH
# The same version as in rust-toolchain.toml, or every run would fetch that one first.
ARG RUST_VERSION=1.100.1
RUN curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \
      | sh -s -- -y --profile minimal --default-toolchain "$RUST_VERSION" --component clippy,rustfmt

WORKDIR /src/native

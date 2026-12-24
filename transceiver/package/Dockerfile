# The Linux (x86_64, arm64) and Windows (x86_64) builds of the transceiver server, from an x86_64 Linux host.
FROM rust:1-bookworm
# (NSIS: Windows' installer. ALSA's headers and library for the server computer's audio devices: x86_64's and, by multiarch, arm64's.)
RUN dpkg --add-architecture arm64 && apt-get update && apt-get install -y --no-install-recommends \
        cmake gcc-aarch64-linux-gnu g++-aarch64-linux-gnu libc6-dev-arm64-cross \
        gcc-mingw-w64-x86-64 g++-mingw-w64-x86-64 zip \
        pkg-config libasound2-dev libasound2-dev:arm64 nsis \
    && rm -rf /var/lib/apt/lists/*
# The source's rust-toolchain.toml asks for "stable": install that one, with the cross targets.
RUN rustup toolchain install stable --profile minimal -c rustfmt -c clippy \
        -t aarch64-unknown-linux-gnu -t x86_64-pc-windows-gnu \
    && rustup default stable && chmod -R a+w "$RUSTUP_HOME" "$CARGO_HOME"
ENV CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
    CC_aarch64_unknown_linux_gnu=aarch64-linux-gnu-gcc \
    CXX_aarch64_unknown_linux_gnu=aarch64-linux-gnu-g++ \
    AR_aarch64_unknown_linux_gnu=aarch64-linux-gnu-ar \
    PKG_CONFIG_ALLOW_CROSS=1 \
    PKG_CONFIG_PATH_aarch64_unknown_linux_gnu=/usr/lib/aarch64-linux-gnu/pkgconfig \
    CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc \
    CC_x86_64_pc_windows_gnu=x86_64-w64-mingw32-gcc \
    CXX_x86_64_pc_windows_gnu=x86_64-w64-mingw32-g++ \
    AR_x86_64_pc_windows_gnu=x86_64-w64-mingw32-ar \
    CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS="-C link-arg=-Wl,-Bstatic -C link-arg=-lssp -C link-arg=-Wl,-Bdynamic -C link-arg=-lmsvcrt -C link-arg=-ladvapi32"
# (The bundled Opus is built with stack protection, which MinGW keeps in libssp: linked in, so no DLL is needed.)
WORKDIR /src/server

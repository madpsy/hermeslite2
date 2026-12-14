# Runtime for Intel Quartus Prime Lite 20.1.1 (Quartus itself is mounted at /opt/intelFPGA_lite).
# Quartus 20.1 predates the build host's distro, so it runs in Ubuntu 20.04 instead.
FROM ubuntu:20.04
ENV DEBIAN_FRONTEND=noninteractive LANG=en_US.UTF-8 LC_ALL=en_US.UTF-8
RUN apt-get update && apt-get install -y --no-install-recommends \
      ca-certificates locales make python3 git xxd \
      libc6 libstdc++6 libglib2.0-0 libfontconfig1 libfreetype6 libsm6 libice6 \
      libx11-6 libxext6 libxrender1 libxtst6 libxi6 libxft2 libtinfo5 libncurses5 \
 && locale-gen en_US.UTF-8 && rm -rf /var/lib/apt/lists/*
# Quartus 20.1 links a TBB malloc proxy; libudev dlopened with RTLD_DEEPBIND then frees
# TBB memory with libc realloc and aborts ("realloc(): invalid pointer"). Preloading libudev avoids it.
ENV LD_PRELOAD=/lib/x86_64-linux-gnu/libudev.so.1
ENV PATH=/opt/intelFPGA_lite/20.1/quartus/bin:$PATH
WORKDIR /work

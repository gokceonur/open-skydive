# A Linux desktop in a box for `open-skydive --bench-tasks`: an X11 screen
# (Xvfb), a small window manager, and what the app needs to build and run.
# The source is mounted at /src when the container runs (see
# scripts/bench-tasks-docker.sh), so the image holds no code and no keys.
FROM rust:1-bookworm

RUN apt-get update && apt-get install -y --no-install-recommends \
      pkg-config clang libclang-dev \
      libx11-dev libxcb1-dev libxrandr-dev libxkbcommon-dev libxkbcommon-x11-0 libxdo-dev libxi-dev libxtst-dev \
      libwayland-dev libegl-dev libgbm-dev libdbus-1-dev libpipewire-0.3-dev \
      libasound2-dev libssl-dev \
      xvfb openbox x11-utils libgl1-mesa-dri libglx-mesa0 fonts-dejavu-core \
    && rm -rf /var/lib/apt/lists/*

ENV DISPLAY=:99 \
    LIBGL_ALWAYS_SOFTWARE=1 \
    OPEN_SKYDIVE_INPUT=enigo
WORKDIR /src

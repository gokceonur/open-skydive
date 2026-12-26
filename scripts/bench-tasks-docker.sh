#!/usr/bin/env bash
# Run the task benchmark (open-skydive --bench-tasks) on a Linux desktop in
# Docker, so it never touches your own screen, mouse or files.
#
#   scripts/bench-tasks-docker.sh [--bench-tasks options, e.g. --only form,drag --repeat 3]
#
# It builds the app inside the container (cached in Docker volumes), starts
# an X11 screen (Xvfb, 1280x800) with the openbox window manager, and runs
# the benchmark there with the [model] section of your config. The key file
# is mounted read-only and never copied into the image. Results and a
# screenshot per task land in target/bench-tasks/ (or $BENCH_OUT).
#
# Note: on Linux without Hyprland the agent aims from the screenshot only
# (no accessibility tree), so scores here can differ from a Mac.
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
case "$(uname)" in
  Darwin) default_cfg="$HOME/Library/Application Support/open-skydive/config.toml" ;;
  *) default_cfg="${XDG_CONFIG_HOME:-$HOME/.config}/open-skydive/config.toml" ;;
esac
cfg="${BENCH_CONFIG:-$default_cfg}"
out="${BENCH_OUT:-$root/target/bench-tasks}"
[ -f "$cfg" ] || { echo "no config at $cfg (set BENCH_CONFIG)" >&2; exit 1; }

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/config" "$out"

# The [model] section without its key settings. BENCH_TOOL_PROTOCOL=native
# or hermes tries the other way of sending tool calls.
model=$(awk '/^\[/{on = ($0 == "[model]")} on' "$cfg" | grep -v -E '^[[:space:]]*api_key(_env|_file)?[[:space:]]*=')
if [ -n "${BENCH_TOOL_PROTOCOL:-}" ]; then
  model=$(printf '%s\n' "$model" | grep -v -E '^[[:space:]]*tool_protocol[[:space:]]*=')
  model=$(printf '%s\ntool_protocol = "%s"' "$model" "$BENCH_TOOL_PROTOCOL")
fi
value() { awk '/^\[/{on = ($0 == "[model]")} on' "$cfg" | sed -n -E "s/^[[:space:]]*$1[[:space:]]*=[[:space:]]*\"(.*)\"[[:space:]]*$/\1/p" | head -1; }

# The key: api_key_file, else the variable api_key_env names, else api_key.
key_file=$(value api_key_file)
key_file="${key_file/#\~/$HOME}"
if [ -z "$key_file" ] || [ ! -f "$key_file" ]; then
  key_file="$work/model.key"
  env_name=$(value api_key_env)
  if [ -n "$env_name" ] && [ -n "${!env_name:-}" ]; then
    printf '%s' "${!env_name}" > "$key_file"
  else
    printf '%s' "$(value api_key)" > "$key_file"
  fi
  chmod 600 "$key_file"
fi

{
  echo "$model"
  echo 'api_key_file = "/run/bench/model.key"'
  # There is no sound in the container.
  printf '\n[voice]\nspeak_replies = false\n'
} > "$work/config/config.toml"

docker build -q -t open-skydive-bench "$root/bench/tasks" > /dev/null
# One build cache per checkout: every checkout is /src inside, so a shared
# cache could take another checkout's newer build for this one's.
cache="osk-bench-target-$(printf '%s' "$root" | cksum | cut -d' ' -f1)"

docker run --rm --init \
  -v "$root":/src \
  -v "$cache":/src/target \
  -v osk-bench-cargo:/usr/local/cargo/registry \
  -v "$work/config":/bench-config \
  -v "$key_file":/run/bench/model.key:ro \
  -v "$out":/out \
  -e OPEN_SKYDIVE_CONFIG_DIR=/bench-config \
  -e OPEN_SKYDIVE_DATA_DIR=/out \
  -e OPEN_SKYDIVE_BENCH_SANDBOX=1 \
  -e RUST_LOG="${RUST_LOG:-open_skydive=warn}" \
  open-skydive-bench bash -c '
    set -e
    Xvfb :99 -screen 0 1280x800x24 -nolisten tcp >/dev/null 2>&1 &
    sleep 1
    openbox >/dev/null 2>&1 &
    sleep 1
    cargo build --release -q
    exec target/release/open-skydive --bench-tasks "$@"
  ' bench "$@"

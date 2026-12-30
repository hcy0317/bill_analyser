#!/usr/bin/env bash
set -euo pipefail

# Keep the cache paths and rustup's active homes identical on act_runner.
rust_version="${1:?Pass the pinned Rust version}"
export CARGO_HOME="$HOME/.cargo"
export RUSTUP_HOME="$HOME/.rustup"
export RUSTUP_TOOLCHAIN="$rust_version"
export PATH="$CARGO_HOME/bin:$PATH"
if [ -n "${GITHUB_PATH:-}" ]; then
  echo "$CARGO_HOME/bin" >> "$GITHUB_PATH"
fi
if [ -n "${GITHUB_ENV:-}" ]; then
  printf 'CARGO_HOME=%s\nRUSTUP_HOME=%s\nRUSTUP_TOOLCHAIN=%s\n' "$CARGO_HOME" "$RUSTUP_HOME" "$rust_version" >> "$GITHUB_ENV"
fi

if command -v rustup >/dev/null 2>&1 && \
   rustup run "$rust_version" rustc --version && \
   rustup run "$rust_version" cargo --version; then
  echo "Using cached Rust $rust_version"
  exit 0
fi

if ! command -v rustup >/dev/null 2>&1; then
  case "$(uname -m)" in
    x86_64) rust_host=x86_64-unknown-linux-gnu ;;
    aarch64) rust_host=aarch64-unknown-linux-gnu ;;
    *) echo 'Unsupported CI Rust architecture' >&2; exit 1 ;;
  esac
  installer_dir="$(mktemp -d)"
  # rustup selects installer/proxy mode from argv[0], so keep this basename.
  installer="$installer_dir/rustup-init"
  trap 'rm -f "$installer"; rmdir "$installer_dir"' EXIT
  # rustup's bootstrap downloader does not retry TLS failures itself.
  curl --proto '=https' --tlsv1.2 --fail --location --show-error \
    --connect-timeout 15 --max-time 90 --retry 3 --retry-delay 2 --retry-all-errors \
    "https://static.rust-lang.org/rustup/dist/$rust_host/rustup-init" -o "$installer"
  chmod +x "$installer"
  "$installer" -y --profile minimal --default-toolchain none --no-modify-path
fi

for attempt in 1 2 3; do
  if rustup toolchain install "$rust_version" --profile minimal --no-self-update; then
    rustup default "$rust_version"
    rustc --version
    cargo --version
    exit 0
  fi
  if [ "$attempt" -lt 3 ]; then sleep "$((attempt * 2))"; fi
done
echo "Failed to install Rust $rust_version after 3 attempts" >&2
exit 1

#!/bin/sh
# Installs the `hyperion` binary and the web app it serves from a GitHub release.
#
#   curl -fsSL https://github.com/RantAI-dev/Hyperion/releases/latest/download/install.sh | sh
#   curl -fsSL .../install.sh | sh -s -- --version 0.1.0 --prefix /opt/hyperion
#
# Layout: <prefix>/bin/hyperion and <prefix>/share/hyperion/{web,embed}, which `hyperion serve`
# finds on its own. The prefix is ~/.local, or /usr/local when run as root.
#
# Environment, each the same as its flag: HYPERION_VERSION (--version), HYPERION_PREFIX (--prefix),
# HYPERION_DOWNLOAD_BASE (--base, a mirror holding the release assets).
#
# POSIX sh, because `curl | sh` runs dash on Debian and Ubuntu. Everything is inside main, so a
# download cut off halfway runs nothing.
set -eu

REPO="RantAI-dev/Hyperion"

say() { printf 'hyperion: %s\n' "$1"; }
fail() { printf 'hyperion: %s\n' "$1" >&2; exit 1; }

usage() {
  cat <<'EOF'
Install Hyperion from a GitHub release.

Usage: install.sh [--version X.Y.Z] [--prefix DIR] [--base URL]

  --version  The release to install, such as 0.1.0. Default: the latest release.
  --prefix   Where to install. Default: ~/.local, or /usr/local when run as root.
  --base     A URL holding the release assets, for a mirror. Default: GitHub releases.
EOF
}

# The Rust target the release builds for this machine.
detect_target() {
  os="$(uname -s)"
  arch="$(uname -m)"
  case "$arch" in
    x86_64 | amd64) arch=x86_64 ;;
    aarch64 | arm64) arch=aarch64 ;;
    *) fail "there is no release for the $arch processor. Build from source: https://github.com/$REPO#develop" ;;
  esac
  case "$os" in
    Linux)
      # The Linux binaries link glibc; Alpine and other musl systems cannot run them.
      if ldd --version 2>&1 | grep -qi musl; then
        fail "this system uses musl libc, and the release binaries need glibc. Use the container image instead: ghcr.io/rantai-dev/hyperion"
      fi
      echo "$arch-unknown-linux-gnu"
      ;;
    Darwin)
      # A shell under Rosetta reports x86_64 on Apple silicon; the native build is the right one.
      if [ "$arch" = x86_64 ] && [ "$(sysctl -n hw.optional.arm64 2>/dev/null || echo 0)" = 1 ]; then
        arch=aarch64
      fi
      echo "$arch-apple-darwin"
      ;;
    *) fail "there is no release for $os. On Windows, use WSL or the container image ghcr.io/rantai-dev/hyperion" ;;
  esac
}

download() {
  if command -v curl >/dev/null 2>&1; then
    case "$1" in
      # A redirect from GitHub must not downgrade to plain HTTP. A --base mirror may be anything.
      https://*) curl --proto '=https' --tlsv1.2 -fsSL --retry 3 -o "$2" "$1" ;;
      *) curl -fsSL --retry 3 -o "$2" "$1" ;;
    esac
  elif command -v wget >/dev/null 2>&1; then
    wget -q -O "$2" "$1"
  else
    fail "this needs curl or wget"
  fi
}

sha256_of() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | cut -d' ' -f1
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | cut -d' ' -f1
  else
    fail "this needs sha256sum or shasum to check the download"
  fi
}

main() {
  version="${HYPERION_VERSION:-}"
  prefix="${HYPERION_PREFIX:-}"
  base="${HYPERION_DOWNLOAD_BASE:-}"
  while [ $# -gt 0 ]; do
    case "$1" in
      --version) [ $# -ge 2 ] || fail "--version needs a value"; version="$2"; shift 2 ;;
      --prefix) [ $# -ge 2 ] || fail "--prefix needs a value"; prefix="$2"; shift 2 ;;
      --base) [ $# -ge 2 ] || fail "--base needs a value"; base="$2"; shift 2 ;;
      -h | --help) usage; exit 0 ;;
      *) usage >&2; fail "unknown option $1" ;;
    esac
  done

  if [ -z "$prefix" ]; then
    if [ "$(id -u)" = 0 ]; then prefix=/usr/local; else prefix="$HOME/.local"; fi
  fi
  if [ -z "$base" ]; then
    case "$version" in
      "") base="https://github.com/$REPO/releases/latest/download" ;;
      v*) base="https://github.com/$REPO/releases/download/$version" ;;
      *) base="https://github.com/$REPO/releases/download/v$version" ;;
    esac
  fi

  target="$(detect_target)"
  archive="hyperion-$target.tar.gz"
  work="$(mktemp -d 2>/dev/null || mktemp -d -t hyperion)"
  trap 'rm -rf "$work"' EXIT INT TERM

  say "downloading $archive${version:+ (v${version#v})}"
  download "$base/$archive" "$work/$archive" || fail "could not download $base/$archive"
  download "$base/SHA256SUMS" "$work/SHA256SUMS" || fail "could not download $base/SHA256SUMS"

  expected="$(awk -v name="$archive" '$2 == name || $2 == "*" name { print $1 }' "$work/SHA256SUMS")"
  [ -n "$expected" ] || fail "SHA256SUMS has no line for $archive"
  actual="$(sha256_of "$work/$archive")"
  [ "$expected" = "$actual" ] || fail "the checksum of $archive does not match SHA256SUMS; nothing was installed"

  tar -xzf "$work/$archive" -C "$work"
  unpacked="$work/hyperion-$target"
  [ -x "$unpacked/bin/hyperion" ] || fail "the archive has no bin/hyperion"

  mkdir -p "$prefix/bin" "$prefix/share" || fail "cannot write to $prefix; pass --prefix or run as root"
  # Copy beside the old files, then rename over them, so a failed copy leaves the old install
  # working. Data such as the encryption key lives elsewhere and is never touched.
  cp "$unpacked/bin/hyperion" "$prefix/bin/.hyperion.new"
  chmod 755 "$prefix/bin/.hyperion.new"
  rm -rf "$prefix/share/.hyperion.new"
  cp -R "$unpacked/share/hyperion" "$prefix/share/.hyperion.new"
  rm -rf "$prefix/share/hyperion"
  mv "$prefix/share/.hyperion.new" "$prefix/share/hyperion"
  mv -f "$prefix/bin/.hyperion.new" "$prefix/bin/hyperion"

  installed="$("$prefix/bin/hyperion" --version 2>/dev/null || true)"
  [ -n "$installed" ] || fail "installed to $prefix/bin/hyperion, but it does not run on this machine"
  say "installed $installed to $prefix/bin/hyperion"

  case ":$PATH:" in
    *":$prefix/bin:"*) ;;
    *)
      say "$prefix/bin is not on your PATH. Add this line to your shell's profile:"
      printf '\n  export PATH="%s/bin:$PATH"\n\n' "$prefix"
      ;;
  esac

  cat <<'EOF'
Next:
  Run a suite locally:     hyperion eval --help
  Start the server:        needs Postgres; see https://github.com/RantAI-dev/Hyperion#install
  Connect a coding agent:  https://github.com/RantAI-dev/Hyperion/blob/main/docs/mcp.md
EOF
}

main "$@"

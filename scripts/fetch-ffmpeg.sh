#!/usr/bin/env bash
# Mette ffmpeg e ffprobe (build LGPL) in app/src-tauri/binaries con il nome che
# Tauri vuole per i sidecar: ffmpeg-<target>[.exe].
#
#   scripts/fetch-ffmpeg.sh linux     # build statica LGPL di BtbN
#   scripts/fetch-ffmpeg.sh windows   # build statica LGPL di BtbN
#   scripts/fetch-ffmpeg.sh macos     # compilata qui, universale (arm64 + x86_64)
#   scripts/fetch-ffmpeg.sh system    # copia quella installata (solo per sviluppo)
set -euo pipefail

FFMPEG_VERSION="${FFMPEG_VERSION:-7.1.1}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="$ROOT/app/src-tauri/binaries"
WORK="${RUNNER_TEMP:-/tmp}/gvmr-ffmpeg"
mkdir -p "$OUT" "$WORK"

btbn_asset() {
  # Nome dell'archivio LGPL statico per la piattaforma, dalla release "latest".
  local pattern="$1"
  curl -fsSL --retry 5 --retry-all-errors --connect-timeout 30 ${GITHUB_TOKEN:+-H "Authorization: Bearer $GITHUB_TOKEN"} \
    https://api.github.com/repos/BtbN/FFmpeg-Builds/releases/latest |
    grep -o '"browser_download_url": *"[^"]*"' | cut -d'"' -f4 |
    grep -E "$pattern" | grep -v shared | grep -v master | head -1
}

case "${1:-}" in
  linux)
    url=$(btbn_asset 'linux64-lgpl-[0-9.]+\.tar\.xz$')
    echo "Scarico $url"
    curl -fsSL --retry 5 --retry-all-errors --connect-timeout 30 "$url" -o "$WORK/ff.tar.xz"
    tar -xJf "$WORK/ff.tar.xz" -C "$WORK"
    dir=$(find "$WORK" -maxdepth 1 -type d -name 'ffmpeg-*' | head -1)
    install -m 755 "$dir/bin/ffmpeg" "$OUT/ffmpeg-x86_64-unknown-linux-gnu"
    install -m 755 "$dir/bin/ffprobe" "$OUT/ffprobe-x86_64-unknown-linux-gnu"
    cp "$dir/LICENSE.txt" "$OUT/FFMPEG-LICENSE.txt" 2>/dev/null || true
    ;;
  windows)
    url=$(btbn_asset 'win64-lgpl-[0-9.]+\.zip$')
    echo "Scarico $url"
    curl -fsSL --retry 5 --retry-all-errors --connect-timeout 30 "$url" -o "$WORK/ff.zip"
    if command -v unzip >/dev/null; then unzip -q -o "$WORK/ff.zip" -d "$WORK"; else 7z x -y -o"$WORK" "$WORK/ff.zip" >/dev/null; fi
    dir=$(find "$WORK" -maxdepth 1 -type d -name 'ffmpeg-*' | head -1)
    cp "$dir/bin/ffmpeg.exe" "$OUT/ffmpeg-x86_64-pc-windows-msvc.exe"
    cp "$dir/bin/ffprobe.exe" "$OUT/ffprobe-x86_64-pc-windows-msvc.exe"
    cp "$dir/LICENSE.txt" "$OUT/FFMPEG-LICENSE.txt" 2>/dev/null || true
    ;;
  macos)
    # Nessuna build LGPL universale affidabile da scaricare: la compiliamo.
    # VideoToolbox e AVFoundation sono compatibili con la LGPL.
    # nasm serve per le ottimizzazioni x86_64 (decodifica MJPEG veloce sui Mac Intel).
    command -v nasm >/dev/null || brew install nasm
    src="$WORK/ffmpeg-$FFMPEG_VERSION"
    if [ ! -d "$src" ]; then
      curl -fsSL --retry 5 --retry-all-errors --connect-timeout 30 "https://ffmpeg.org/releases/ffmpeg-$FFMPEG_VERSION.tar.xz" -o "$WORK/src.tar.xz"
      tar -xJf "$WORK/src.tar.xz" -C "$WORK"
    fi
    for arch in arm64 x86_64; do
      if [ ! -x "$WORK/$arch/bin/ffmpeg" ]; then
        rm -rf "$WORK/build-$arch" && mkdir -p "$WORK/build-$arch" && cd "$WORK/build-$arch"
        "$src/configure" --prefix="$WORK/$arch" --arch="$arch" --target-os=darwin \
          --cc="clang -arch $arch" --enable-cross-compile \
          --extra-cflags="-mmacosx-version-min=11.0" --extra-ldflags="-mmacosx-version-min=11.0" \
          --disable-gpl --disable-nonfree --enable-static --disable-shared \
          --disable-doc --disable-debug --disable-ffplay --disable-sdl2 --disable-xlib \
          --disable-libxcb --disable-iconv --disable-lzma --disable-bzlib \
          --enable-videotoolbox --enable-audiotoolbox --enable-avfoundation
        make -j"$(sysctl -n hw.ncpu)" && make install
      fi
    done
    for b in ffmpeg ffprobe; do
      lipo -create "$WORK/arm64/bin/$b" "$WORK/x86_64/bin/$b" -output "$OUT/$b-universal-apple-darwin"
      cp "$OUT/$b-universal-apple-darwin" "$OUT/$b-aarch64-apple-darwin"
      cp "$OUT/$b-universal-apple-darwin" "$OUT/$b-x86_64-apple-darwin"
    done
    cp "$src/COPYING.LGPLv2.1" "$OUT/FFMPEG-LICENSE.txt"
    ;;
  system)
    triple=$(rustc -vV | sed -n 's/^host: //p')
    ext=""; [[ "$triple" == *windows* ]] && ext=".exe"
    for b in ffmpeg ffprobe; do
      cp "$(command -v $b)" "$OUT/$b-$triple$ext"
    done
    ;;
  *)
    echo "uso: $0 linux|windows|macos|system" >&2
    exit 2
    ;;
esac
ls -l "$OUT"

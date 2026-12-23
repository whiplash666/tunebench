#!/bin/sh
# Builds the installers into ../dist.
#   ./build.sh          both
#   ./build.sh deb      Debian / Ubuntu package
#   ./build.sh windows  Windows setup (needs nsis and the x86_64-pc-windows-gnu target)
set -eu
here=$(cd "$(dirname "$0")" && pwd)
app=$here/../app
dist=$here/../dist
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$app/Cargo.toml" | head -1)
what=${1:-all}
mkdir -p "$dist"

build_deb() {
    (cd "$app" && cargo build --release)
    root=$(mktemp -d)
    install -Dm755 "$app/target/release/tunebench" "$root/usr/bin/tunebench"
    strip "$root/usr/bin/tunebench"
    install -Dm644 "$here/tunebench.desktop" "$root/usr/share/applications/tunebench.desktop"
    install -Dm644 "$here/tunebench.png" "$root/usr/share/icons/hicolor/256x256/apps/tunebench.png"
    arch=$(dpkg --print-architecture)
    glibc=$(objdump -T "$root/usr/bin/tunebench" | grep -o 'GLIBC_[0-9.]*' | sort -uV | tail -1 | cut -d_ -f2)
    mkdir -p "$root/DEBIAN"
    # The graphics libraries are loaded at run time, so they are listed by hand.
    cat > "$root/DEBIAN/control" <<EOF
Package: tunebench
Version: $version
Architecture: $arch
Maintainer: TuneBench <noreply@localhost>
Section: electronics
Priority: optional
Installed-Size: $(du -sk "$root/usr" | cut -f1)
Depends: libc6 (>= $glibc), libgcc-s1, libgl1, libegl1, libx11-6, libx11-xcb1, libxcursor1, libxi6, libxrandr2, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0
Recommends: xdg-desktop-portal-gtk | zenity
Description: ECU tuning application for rusEFI and MegaSquirt
 Dashboards, tables, auto-tune, data and trigger logging, component tests
 and burning settings to the engine computer over a serial port.
EOF
    chmod 755 "$root"
    dpkg-deb --root-owner-group --build "$root" "$dist/tunebench_${version}_${arch}.deb"
    rm -rf "$root"
}

build_windows() {
    target=x86_64-pc-windows-gnu
    command -v makensis >/dev/null || { echo "Brak NSIS: sudo apt install nsis" >&2; exit 1; }
    (cd "$app" && cargo build --release --target $target)
    exe=$app/target/$target/release/tunebench.exe
    x86_64-w64-mingw32-strip "$exe"
    makensis -V2 -DVERSION="$version" -DEXE="$exe" -DICON="$here/tunebench.ico" \
        -DOUT="$dist/TuneBench-${version}-setup.exe" "$here/windows.nsi"
}

case $what in
    deb) build_deb ;;
    windows) build_windows ;;
    all) build_deb; build_windows ;;
    *) echo "użycie: $0 [deb|windows]" >&2; exit 2 ;;
esac
ls -l "$dist"

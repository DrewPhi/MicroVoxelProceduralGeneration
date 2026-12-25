#!/usr/bin/env bash
# Invoked by the desktop release workflow from the frontier workspace.
set -euo pipefail
: "${TARGET:?}" "${PACKAGE:?}"
out="$PWD/output/desktop"
mkdir -p "$out/dist"
stage=$(mktemp -d "$out/stage-XXXXXXXX")
dist="$out/dist"
bin="$PWD/target/$TARGET/release/frontier"
stem="MicroVoxel-6.8-$PACKAGE"

case "$PACKAGE" in
  windows-x64)
    cp "$bin.exe" "$dist/$stem.exe"
    "$dist/$stem.exe" --launcher-check
    ;;
  macos-apple-silicon|macos-intel)
    app="$stage/MicroVoxel.app"
    mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$stage/verify"
    install -m 755 "$bin" "$app/Contents/MacOS/MicroVoxel"
    cp ../LICENSE "$app/Contents/Resources/LICENSE.txt"
    cp tools/desktop/Info.plist "$app/Contents/Info.plist"
    plutil -replace CFBundleVersion -string "68.${GITHUB_RUN_NUMBER:-3}" "$app/Contents/Info.plist"
    plutil -lint "$app/Contents/Info.plist"
    codesign --force --sign - "$app"
    ditto -c -k --keepParent "$app" "$dist/$stem.zip"
    ditto -x -k "$dist/$stem.zip" "$stage/verify"
    codesign --verify --strict --verbose "$stage/verify/MicroVoxel.app"
    "$stage/verify/MicroVoxel.app/Contents/MacOS/MicroVoxel" --launcher-check
    ;;
  linux-x64)
    mkdir -p "$stage/MicroVoxel" "$stage/verify"
    install -m 755 "$bin" "$stage/MicroVoxel/MicroVoxel"
    cp ../LICENSE "$stage/MicroVoxel/LICENSE.txt"
    tar -C "$stage" -czf "$dist/$stem.tar.gz" MicroVoxel
    tar -C "$stage/verify" -xzf "$dist/$stem.tar.gz"
    test -x "$stage/verify/MicroVoxel/MicroVoxel"
    "$stage/verify/MicroVoxel/MicroVoxel" --launcher-check
    root="$stage/deb"
    mkdir -p "$root/DEBIAN" "$root/usr/share/applications" "$root/usr/share/doc/microvoxel"
    install -Dm755 "$bin" "$root/usr/bin/microvoxel"
    install -Dm644 tools/desktop/microvoxel.svg "$root/usr/share/icons/hicolor/scalable/apps/microvoxel.svg"
    cp ../LICENSE "$root/usr/share/doc/microvoxel/copyright"
    cat > "$root/DEBIAN/control" <<EOF
Package: microvoxel
Version: 6.8.0~preview${GITHUB_RUN_NUMBER:-3}
Architecture: amd64
Maintainer: DrewPhi <DrewPhi@users.noreply.github.com>
Depends: libc6 (>= 2.35), libgcc-s1, libx11-6, libx11-xcb1, libxkbcommon-x11-0, libxrandr2, libxi6, libxcursor1, libvulkan1
Description: MicroVoxel Earth desktop preview
 Explore procedural voxel terrain, excavate and fly aircraft.
EOF
    cat > "$root/usr/share/applications/microvoxel.desktop" <<'EOF'
[Desktop Entry]
Name=MicroVoxel
Comment=Explore a procedural voxel world
Exec=/usr/bin/microvoxel
Type=Application
Icon=microvoxel
Terminal=false
Categories=Game;Simulation;
EOF
    dpkg-deb --root-owner-group --build "$root" "$dist/$stem.deb"
    dpkg-deb --extract "$dist/$stem.deb" "$stage/unpacked"
    "$stage/unpacked/usr/bin/microvoxel" --launcher-check
    ;;
  *) exit 2 ;;
esac

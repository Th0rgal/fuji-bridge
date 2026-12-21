{ lib
, stdenv
, fetchurl
, autoPatchelfHook
, rustPlatform
, pkg-config
, makeWrapper
, gnutar
, zstd
, clang
, lld
, binutils
, rclone
, sqlite
, dbus
, xdg-utils
, wayland
, libxkbcommon
, freetype
, harfbuzz
, fontconfig
, vulkan-loader
, lean-ui ? null
}:

let
  leanVersion = lib.removeSuffix "\n" (lib.removePrefix "leanprover/lean4:v" (builtins.readFile ../desktop/lean/lean-toolchain));
  leanArchiveSpec = {
    x86_64-linux = {
      artifact = "lean-${leanVersion}-linux.tar.zst";
      sha256 = "dd354d8f12414de3ca9c53290c70c38f4272bd6d6c9b659da24fd3438873bea1";
    };
    aarch64-linux = {
      artifact = "lean-${leanVersion}-linux_aarch64.tar.zst";
      sha256 = "58a922df91f3ffb084639f0cacc2cf370716c520a41d26c2a4da7e22fc31078f";
    };
  }.${stdenv.hostPlatform.system}
    or (throw "Unsupported system for Lean ${leanVersion}: ${stdenv.hostPlatform.system}");

  leanToolchain = stdenv.mkDerivation {
    pname = "lean4-bin";
    version = leanVersion;
    src = fetchurl {
      url = "https://github.com/leanprover/lean4/releases/download/v${leanVersion}/${leanArchiveSpec.artifact}";
      inherit (leanArchiveSpec) sha256;
    };
    nativeBuildInputs = [ gnutar zstd autoPatchelfHook ];
    buildInputs = [ stdenv.cc.cc.lib ];
    dontConfigure = true;
    dontBuild = true;
    unpackPhase = ''
      runHook preUnpack
      mkdir -p "$out"
      tar --zstd -xf "$src" --strip-components=1 -C "$out"
      runHook postUnpack
    '';
    installPhase = ''
      runHook preInstall
      test -x "$out/bin/lean"
      test -x "$out/bin/lake"
      runHook postInstall
    '';
  };

  rustBins = rustPlatform.buildRustPackage {
    pname = "fuji-bridge-daemon";
    version = "2.0.0";

    src = lib.cleanSourceWith {
      src = ../.;
      filter = name: _type:
        let rel = lib.removePrefix "${toString ../.}/" (toString name);
        in !(lib.hasPrefix "desktop" rel || lib.hasPrefix "nix" rel || rel == "flake.nix" || rel == "flake.lock");
    };
    cargoLock.lockFile = ../Cargo.lock;

    cargoBuildFlags = [
      "-p" "fuji-daemon"
      "--bin" "fuji-bridged"
      "--bin" "fuji-bridge-cli"
    ];

    nativeBuildInputs = [ pkg-config ];
    buildInputs = [ sqlite ];

    # Unit/protocol tests run cleanly offline inside the Nix sandbox.
    cargoTestFlags = [ "-p" "fuji-core" "-p" "fuji-daemon" ];
  };

  leanDesktop = stdenv.mkDerivation {
    pname = "fuji-bridge-desktop";
    version = "2.0.0";
    src = ../desktop/lean;

    nativeBuildInputs = [ pkg-config clang lld binutils ];
    buildInputs = [
      wayland
      libxkbcommon
      freetype
      harfbuzz
      fontconfig
    ];

    dontConfigure = true;

    buildPhase = ''
      runHook preBuild
      export HOME="$TMPDIR/home"
      mkdir -p "$HOME"
      export LEAN_CC="${clang}/bin/clang"
      export LEAN_AR="${binutils}/bin/ar"
      export PATH="$PATH:${leanToolchain}/bin"
      export LEANUI_TEXT_CFLAGS="$(pkg-config --cflags freetype2 harfbuzz fontconfig)"
      export CPATH="$(pkg-config --cflags-only-I wayland-client xkbcommon freetype2 harfbuzz fontconfig | sed 's/-I//g; s/ /:/g')''${CPATH:+:$CPATH}"
      export LIBRARY_PATH="${leanToolchain}/lib:$(pkg-config --libs-only-L wayland-client xkbcommon freetype2 harfbuzz fontconfig | sed 's/-L//g; s/ /:/g')''${LIBRARY_PATH:+:$LIBRARY_PATH}"
      export LEAN_NUM_THREADS=2
      export SANDBOXED_ALLOW_RAW_LAKE=1
      rm -rf .lake/packages/lean-ui
      mkdir -p .lake/packages/lean-ui
      cp -r --no-preserve=mode ${lean-ui}/* .lake/packages/lean-ui/
      lake build fuji-bridge-desktop
      lake build FujiDesktopSpec
      runHook postBuild
    '';

    doCheck = true;
    checkPhase = ''
      runHook preCheck
      .lake/build/bin/fuji-bridge-desktop --self-test
      runHook postCheck
    '';

    installPhase = ''
      runHook preInstall
      install -Dm0755 .lake/build/bin/fuji-bridge-desktop "$out/bin/fuji-bridge-desktop"
      runHook postInstall
    '';
  };
in
stdenv.mkDerivation {
  pname = "fuji-bridge";
  version = "2.0.0";
  src = ../.;

  nativeBuildInputs = [ makeWrapper ];
  dontConfigure = true;
  dontBuild = true;

  installPhase = ''
    runHook preInstall
    mkdir -p "$out/bin"

    install -Dm0755 "${rustBins}/bin/fuji-bridged" "$out/bin/fuji-bridged"
    install -Dm0755 "${rustBins}/bin/fuji-bridge-cli" "$out/bin/fuji-bridge-cli"
    install -Dm0755 "${leanDesktop}/bin/fuji-bridge-desktop" "$out/bin/.fuji-bridge-desktop-unwrapped"

    wrapProgram "$out/bin/fuji-bridged" \
      --prefix PATH : "${lib.makeBinPath [ rclone ]}"
    wrapProgram "$out/bin/fuji-bridge-cli" \
      --prefix PATH : "${lib.makeBinPath [ rclone ]}"

    cat > "$out/bin/fuji-bridge-desktop" <<'SH'
#!${stdenv.shell}
set -euo pipefail
SELF_DIR="$(cd -- "$(dirname -- "$0")" && pwd)"
RUNTIME_DIR="''${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"
export XDG_RUNTIME_DIR="$RUNTIME_DIR"
export FUJI_BRIDGE_SOCKET="''${FUJI_BRIDGE_SOCKET:-$RUNTIME_DIR/fuji-bridged.sock}"
if [[ -z "''${FUJI_BRIDGE_PHOTOS_DIR:-}" ]]; then
  if [[ -d "$HOME/Pictures/fuji" ]]; then
    export FUJI_BRIDGE_PHOTOS_DIR="$HOME/Pictures/fuji"
  else
    export FUJI_BRIDGE_PHOTOS_DIR="$HOME/Pictures/Fuji Bridge"
  fi
fi
export FUJI_BRIDGE_CLI="$SELF_DIR/fuji-bridge-cli"
export PATH="$SELF_DIR:${lib.makeBinPath [ rclone dbus xdg-utils ]}:$PATH"
export LD_LIBRARY_PATH="${lib.makeLibraryPath [ vulkan-loader ]}:/run/opengl-driver/lib''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"

if [[ ! -S "$FUJI_BRIDGE_SOCKET" ]]; then
  nohup "$SELF_DIR/fuji-bridged" --socket "$FUJI_BRIDGE_SOCKET" --photos-dir "$FUJI_BRIDGE_PHOTOS_DIR" \
    >"$RUNTIME_DIR/fuji-bridged.log" 2>&1 &
  for _ in $(seq 1 40); do
    [[ -S "$FUJI_BRIDGE_SOCKET" ]] && break
    sleep 0.05
  done
fi

exec "$SELF_DIR/.fuji-bridge-desktop-unwrapped" "$@"
SH
    chmod 0755 "$out/bin/fuji-bridge-desktop"

    install -Dm0644 desktop/assets/fuji-bridge.desktop "$out/share/applications/fuji-bridge.desktop"
    install -Dm0644 docs/icon.png "$out/share/icons/hicolor/512x512/apps/fuji-bridge.png"
    runHook postInstall
  '';

  passthru = {
    inherit lean-ui rustBins leanDesktop;
  };

  meta = with lib; {
    description = "Local-first Fujifilm X-series photo bridge (USB PTP, BLE wake, Wi-Fi, MakerNote recipes, B2 archive, pure LeanUI desktop)";
    homepage = "https://github.com/Th0rgal/fuji-bridge";
    license = licenses.mit;
    platforms = platforms.linux;
    mainProgram = "fuji-bridge-desktop";
  };
}

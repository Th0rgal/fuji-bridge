{ lib
, rustPlatform
, pkg-config
, makeWrapper
, rclone
, lean-ui ? null
}:

rustPlatform.buildRustPackage {
  pname = "fuji-bridge";
  version = "2.0.0";

  src = ../.;
  cargoLock.lockFile = ../Cargo.lock;

  cargoBuildFlags = [
    "-p" "fuji-daemon"
    "--bin" "fuji-bridged"
    "--bin" "fuji-bridge-cli"
  ];

  nativeBuildInputs = [ pkg-config makeWrapper ];

  # Unit/protocol tests run cleanly offline inside the Nix sandbox.
  cargoTestFlags = [ "-p" "fuji-core" "-p" "fuji-daemon" ];

  postInstall = ''
    install -Dm644 desktop/assets/fuji-bridge.desktop $out/share/applications/fuji-bridge.desktop
    install -Dm644 docs/icon.png $out/share/icons/hicolor/512x512/apps/fuji-bridge.png
    wrapProgram $out/bin/fuji-bridged --prefix PATH : ${lib.makeBinPath [ rclone ]}
    wrapProgram $out/bin/fuji-bridge-cli --prefix PATH : ${lib.makeBinPath [ rclone ]}
  '';

  passthru = {
    inherit lean-ui;
  };

  meta = with lib; {
    description = "Local-first Fujifilm X-series photo bridge (USB PTP, BLE wake, Wi-Fi, MakerNote recipes, B2 archive)";
    homepage = "https://github.com/Th0rgal/fuji-bridge";
    license = licenses.mit;
    platforms = platforms.linux;
    mainProgram = "fuji-bridge-cli";
  };
}

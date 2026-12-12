# rtk (rtk-ai/rtk) — pinned source build of the release tag, full edition.
# Opt-in via flake packages.rtk and cda.aitools.rtk (ADR-001 / ADR-003).
# Not the unrelated `rtk` crate of crates.io.
{
  lib,
  rustPlatform,
  fetchFromGitHub,
  git,
}:
let
  version = "1.3.0";
in
rustPlatform.buildRustPackage {
  pname = "rtk";
  inherit version;

  src = fetchFromGitHub {
    owner = "rtk-ai";
    repo = "rtk";
    rev = "v${version}"; # commit b3693b49c56ce2bf8d6529600a8a586345a6f226
    hash = "sha256:1p81n9qgvmcj0smcfbkrh2qhp6aahay0djp9dn319xihx7ryrcf4";
  };

  cargoHash = "sha256-rom7Axo1S0J8mqddO3K5qZdzlyBFKTVmkzXeZzLA1qU=";

  # Unit tests only: the integration tests (tests/) run stub programs that the build
  # sandbox cannot execute.
  cargoTestFlags = ["--lib" "--bins"];
  nativeCheckInputs = [git];

  # Default cargo features = full edition (links the BUSL-1.1 engine/), whose
  # licence must ship with every copy.
  postInstall = ''
    install -Dm644 LICENSE $out/share/doc/rtk/LICENSE
    install -Dm644 engine/LICENSE $out/share/doc/rtk/LICENSE-ENGINE
  '';

  # `gain` only exists in rtk-ai's rtk, not in the crates.io namesake.
  doInstallCheck = true;
  installCheckPhase = ''
    runHook preInstallCheck
    export HOME=$TMPDIR RTK_TELEMETRY_DISABLED=1
    test "$($out/bin/rtk --version)" = "rtk ${version}"
    $out/bin/rtk gain
    runHook postInstallCheck
  '';

  meta = with lib; {
    description = "CLI proxy that compresses command output for coding agents";
    homepage = "https://github.com/rtk-ai/rtk";
    # bsl11 is unfree for nixpkgs: consumers must allow "rtk" (see flake.nix).
    license = [licenses.asl20 licenses.bsl11];
    mainProgram = "rtk";
    platforms = platforms.unix;
  };
}

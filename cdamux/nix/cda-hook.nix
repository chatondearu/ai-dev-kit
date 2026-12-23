# cda-hook alone (PRD-533): the kit hooks and worker guards, no tmux / TUI crates.
# The cdamux package (package.nix) builds the whole workspace and ships it too.
{
  lib,
  rustPlatform,
}:
rustPlatform.buildRustPackage {
  pname = "cda-hook";
  version = (lib.importTOML ../Cargo.toml).workspace.package.version;

  src = lib.cleanSource ../.;
  cargoLock.lockFile = ../Cargo.lock;

  cargoBuildFlags = ["-p" "cda-hook"];
  cargoTestFlags = ["-p" "cda-hook"];
  # The guard tests run git in temp repos; `cargo test -p cda-hook` covers them in verify.
  doCheck = false;

  meta = with lib; {
    description = "ai-dev-kit hooks and cdamux worker guards (no node)";
    homepage = "https://github.com/chatondearu/ai-dev-kit/tree/main/cdamux";
    license = licenses.mit;
    mainProgram = "cda-hook";
  };
}

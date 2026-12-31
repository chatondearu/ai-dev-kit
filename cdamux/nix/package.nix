# cdamux CLI + cdamuxd + cda-hook (the worker guards and the session hooks, found next to
# cdamux at spawn; in-tree; used by cda.aitools Nix modules).
# Also ships share/cdamux/hooks (a `cda-hook` link the wired hook commands name, the thin
# opencode plugin; no node, PRD-533) and bin/cdamux-hooks to wire them.
{
  lib,
  rustPlatform,
  pkg-config,
  makeWrapper,
  jq,
  coreutils,
  runtimeShell,
  # The kit commit, for `cdamux --version`: the source copied here has no .git.
  commit ? null,
}:
rustPlatform.buildRustPackage {
  pname = "cdamux";
  version = (lib.importTOML ../Cargo.toml).workspace.package.version;

  src = lib.cleanSource ../.;
  cargoLock.lockFile = ../Cargo.lock;

  nativeBuildInputs = [pkg-config makeWrapper];

  env = lib.optionalAttrs (commit != null) {CDAMUX_COMMIT = commit;};

  # Integration tests expect tmux on PATH; package build only.
  doCheck = false;

  postInstall = ''
    # Workers refuse to spawn without it (cda_hook_bin): fail the build instead.
    test -x $out/bin/cda-hook
    hooks=$out/share/cdamux/hooks
    mkdir -p $hooks
    cp hooks/opencode-subagent.js hooks/cdamux-hooks $hooks/
    substituteInPlace $hooks/cdamux-hooks --replace-fail '#!/usr/bin/env bash' '#!${runtimeShell}' \
      --replace-fail 'PACKAGED=0' 'PACKAGED=1'
    ln -s $out/bin/cda-hook $hooks/cda-hook
    makeWrapper $hooks/cdamux-hooks $out/bin/cdamux-hooks \
      --prefix PATH : ${lib.makeBinPath [jq coreutils]}
  '';

  meta = with lib; {
    description = "AI agent session orchestration on tmux";
    homepage = "https://github.com/chatondearu/ai-dev-kit/tree/main/cdamux";
    license = licenses.mit;
    mainProgram = "cdamux";
  };
}

# kiss hooks (skill cda-kiss) for the cda.aitools kissHooks activation: SKILL.md (read by
# `cda-hook kiss` at run time), a `cda-hook` link so hook commands need no host binary (no
# node, PRD-533), the status line and bin/kiss-hooks to wire them into Claude Code settings
# with literal store paths.
{
  lib,
  stdenvNoCC,
  callPackage,
  makeWrapper,
  jq,
  coreutils,
  runtimeShell,
}:
let
  cdaHook = callPackage ../../cdamux/nix/cda-hook.nix {};
in
stdenvNoCC.mkDerivation {
  pname = "cda-kiss-hooks";
  version = "0.0.1";

  src = lib.cleanSource ../../skills/quality/cda-kiss;

  nativeBuildInputs = [makeWrapper];
  dontBuild = true;

  installPhase = ''
    runHook preInstall
    kiss=$out/share/cda-kiss
    mkdir -p $kiss/hooks
    cp SKILL.md $kiss/
    install -m755 hooks/kiss-hooks hooks/kiss-statusline.sh $kiss/hooks/
    substituteInPlace $kiss/hooks/kiss-hooks $kiss/hooks/kiss-statusline.sh \
      --replace-fail '#!/usr/bin/env bash' '#!${runtimeShell}'
    ln -s ${cdaHook}/bin/cda-hook $kiss/hooks/cda-hook
    makeWrapper $kiss/hooks/kiss-hooks $out/bin/kiss-hooks \
      --prefix PATH : ${lib.makeBinPath [jq coreutils]}
    runHook postInstall
  '';

  meta = {
    description = "kiss code-attitude hooks (ai-dev-kit cda-kiss) run by cda-hook";
    license = lib.licenses.mit;
    mainProgram = "kiss-hooks";
  };
}

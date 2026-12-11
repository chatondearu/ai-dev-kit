# kiss hooks (skill cda-kiss) for the cda.aitools kissHooks activation: the hooks,
# ../SKILL.md (lib.js reads it), a `node` link so hook commands never need a host node,
# and bin/kiss-hooks to wire them into Claude Code settings with literal store paths.
{
  lib,
  stdenvNoCC,
  makeWrapper,
  nodejs,
  jq,
  coreutils,
  runtimeShell,
}:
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
    cp hooks/*.js $kiss/hooks/
    install -m755 hooks/kiss-hooks hooks/kiss-statusline.sh $kiss/hooks/
    substituteInPlace $kiss/hooks/kiss-hooks $kiss/hooks/kiss-statusline.sh \
      --replace-fail '#!/usr/bin/env bash' '#!${runtimeShell}'
    ln -s ${nodejs}/bin/node $kiss/hooks/node
    makeWrapper $kiss/hooks/kiss-hooks $out/bin/kiss-hooks \
      --prefix PATH : ${lib.makeBinPath [jq coreutils]}
    runHook postInstall
  '';

  meta = {
    description = "kiss code-attitude hooks (ai-dev-kit cda-kiss) with a pinned node";
    license = lib.licenses.mit;
    mainProgram = "kiss-hooks";
  };
}

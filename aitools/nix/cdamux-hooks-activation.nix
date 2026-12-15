# Shared agent hooks activation oneshot for darwin + NixOS services: cdamux hooks
# (cdamuxPkg) then kiss hooks (kissHooksPkg), in order, so the two writers of the Claude
# settings never race. Pass null to skip one. Both write literal store paths.
{
  pkgs,
  lib,
  cdamuxPkg,
  kissHooksPkg ? null,
  a,
}:
pkgs.writeShellScript "cda-cdamux-hooks-activate" ''
  set -euo pipefail
  ${lib.optionalString (a.cdamux.hooks.claudeConfigDir != null) "export CLAUDE_CONFIG_DIR=${lib.escapeShellArg a.cdamux.hooks.claudeConfigDir}"}
  ${lib.optionalString ((a.cdamux.home or null) != null) "export CDAMUX_HOME=${lib.escapeShellArg a.cdamux.home}"}
  ${lib.optionalString (cdamuxPkg != null) "${cdamuxPkg}/bin/cdamux-hooks wire"}
  ${lib.optionalString (kissHooksPkg != null) ''
    # Like cdamux's auto targets: users without a Claude config dir are left alone.
    [ ! -d "''${CLAUDE_CONFIG_DIR:-$HOME/.claude}" ] || ${kissHooksPkg}/bin/kiss-hooks wire''}
  ${lib.optionalString (kissHooksPkg != null) ''
    # Grok (once ~/.grok exists): rewrite its cda-kiss.json to the current store paths.
    # cdamux.json is never touched.
    [ ! -d "''${GROK_HOME:-$HOME/.grok}" ] || ${kissHooksPkg}/bin/kiss-hooks wire grok''}
  echo "agent hooks wired; running agents keep the old ones until: cdamux restart --all"
''

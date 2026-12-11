# nix-darwin: launchd user agents (no config.* at module top level).
{
  config,
  lib,
  pkgs,
  cdamuxPkg,
  kissHooksPkg,
  graphifyPkg,
  moshiHookFor,
  ...
}:
let
  cdamuxHooksOn = config.cda.aitools.cdamux.hooks.enable && cdamuxPkg != null;
in {
  config = lib.mkMerge [
    (lib.mkIf (
      config.cda.aitools.enable
      && config.cda.aitools.graphify.enable
      && config.cda.aitools.graphify.installMethod != "none"
      && config.cda.aitools.user != null
    ) (
      let
        a = config.cda.aitools;
        activateExec = import ./graphify-activation.nix {
          inherit pkgs lib graphifyPkg a;
          pathTail = "/run/current-system/sw/bin:/opt/homebrew/bin:/usr/bin:/bin:$PATH";
        };
      in {
        launchd.user.agents.cda-graphify-install = {
          serviceConfig = {
            # nix-darwin types ProgramArguments as listOf str: coerce the script path.
            ProgramArguments = ["${activateExec}"];
            RunAtLoad = true;
            KeepAlive = false;
          };
        };
      }
    ))
    (lib.mkIf (
      config.cda.aitools.enable
      && (cdamuxHooksOn || config.cda.aitools.kissHooks.enable)
      && config.cda.aitools.user != null
    ) {
      # Reloaded (so re-run) whenever a hooks store path changes, and at login.
      launchd.user.agents.cda-cdamux-hooks = {
        serviceConfig = {
          ProgramArguments = ["${import ./cdamux-hooks-activation.nix {
            inherit pkgs lib;
            cdamuxPkg = if cdamuxHooksOn then cdamuxPkg else null;
            kissHooksPkg = if config.cda.aitools.kissHooks.enable then kissHooksPkg else null;
            a = config.cda.aitools;
          }}"];
          RunAtLoad = true;
          KeepAlive = false;
          EnvironmentVariables = lib.optionalAttrs (config.cda.aitools.cdamux.home != null) {
            CDAMUX_HOME = config.cda.aitools.cdamux.home;
          };
        };
      };
    })
    (lib.mkIf (config.cda.aitools.enable && config.cda.aitools.cdamuxd.enable) (
      let
        a = config.cda.aitools;
        cdamuxdBin =
          if cdamuxPkg != null
          then "${cdamuxPkg}/bin/cdamuxd"
          else a.darwin.cdamuxdPath;
      in {
        launchd.user.agents.cdamuxd = {
          serviceConfig = {
            ProgramArguments = [cdamuxdBin];
            RunAtLoad = true;
            # Relaunch on failure only: cdamuxd exits 0 when listen_tailnet is false.
            KeepAlive = { SuccessfulExit = false; };
            # Nix tmux lives under /run/current-system/sw/bin — without it
            # cdamuxd cannot poll and session STATE stays unknown.
            EnvironmentVariables =
              {
                PATH = "/run/current-system/sw/bin:/opt/homebrew/bin:/opt/homebrew/sbin:/usr/local/bin:/Users/${a.user}/.local/bin:/usr/bin:/bin";
              }
              // lib.optionalAttrs (a.cdamux.home != null) {
                CDAMUX_HOME = a.cdamux.home;
              };
          };
        };
      }
    ))
    (lib.mkIf (config.cda.aitools.enable && config.cda.aitools.moshiHook.enable) (
      let
        moshiHookPkg = moshiHookFor config.cda.aitools.moshiHook.version;
      in {
        launchd.user.agents.moshi-hook = {
          serviceConfig = {
            ProgramArguments = ["${moshiHookPkg}/bin/moshi-hook" "serve"];
            RunAtLoad = true;
            KeepAlive = true;
            EnvironmentVariables = {
              MOSHI_HOOK_SKIP_FIRST_RUN = "1";
            };
          };
        };
      }
    ))
  ];
}

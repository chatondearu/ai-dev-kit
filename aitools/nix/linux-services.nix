# NixOS: mosh + systemd user units (no config.* at module top level).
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
    (lib.mkIf (config.cda.aitools.enable && config.cda.aitools.mosh.enable) {
      programs.mosh.enable = true;
    })
    (lib.mkIf (
      config.cda.aitools.enable
      && config.cda.aitools.graphify.enable
      && config.cda.aitools.graphify.installMethod != "none"
      && config.cda.aitools.user != null
      && config.cda.aitools.systemdUser.enable
    ) (
      let
        a = config.cda.aitools;
        activateExec = import ./graphify-activation.nix {
          inherit pkgs lib graphifyPkg a;
          pathTail = "/run/current-system/sw/bin:$PATH";
        };
        cond =
          lib.optionalAttrs (a.systemdUser.conditionUser != null) {
            unitConfig.ConditionUser = a.systemdUser.conditionUser;
          };
      in {
        systemd.user.services.cda-graphify-install = {
          description = "Register Graphify agent skill (idempotent)";
          wantedBy = ["default.target"];
          serviceConfig = {
            Type = "oneshot";
            RemainAfterExit = true;
            ExecStart = activateExec;
          };
        }
        // cond;
      }
    ))
    (lib.mkIf (
      config.cda.aitools.enable
      && (cdamuxHooksOn || config.cda.aitools.kissHooks.enable)
      && config.cda.aitools.user != null
      && config.cda.aitools.systemdUser.enable
    ) {
      systemd.user.services.cda-cdamux-hooks = {
        description = "Wire cdamux / kiss agent hooks (idempotent)";
        wantedBy = ["default.target"];
        serviceConfig = {
          Type = "oneshot";
          RemainAfterExit = true;
          ExecStart = import ./cdamux-hooks-activation.nix {
            inherit pkgs lib;
            cdamuxPkg = if cdamuxHooksOn then cdamuxPkg else null;
            kissHooksPkg = if config.cda.aitools.kissHooks.enable then kissHooksPkg else null;
            a = config.cda.aitools;
          };
          Environment = lib.optional (config.cda.aitools.cdamux.home != null)
            "CDAMUX_HOME=${config.cda.aitools.cdamux.home}";
        };
      }
      // lib.optionalAttrs (config.cda.aitools.systemdUser.conditionUser != null) {
        unitConfig.ConditionUser = config.cda.aitools.systemdUser.conditionUser;
      };
    })
    (lib.mkIf (
      config.cda.aitools.enable && config.cda.aitools.cdamux.home != null
    ) {
      # Graphical sessions (pam) do not source /etc/profile.
      environment.sessionVariables.CDAMUX_HOME = config.cda.aitools.cdamux.home;
    })
    (lib.mkIf (
      config.cda.aitools.enable
      && config.cda.aitools.systemdUser.enable
      && config.cda.aitools.cdamuxd.enable
      && cdamuxPkg != null
    ) (
      let
        cond =
          lib.optionalAttrs (config.cda.aitools.systemdUser.conditionUser != null) {
            unitConfig.ConditionUser = config.cda.aitools.systemdUser.conditionUser;
          };
        cdamuxHome = config.cda.aitools.cdamux.home;
      in {
        systemd.user.services.cdamuxd = {
          description = "cdamux daemon (tmux session cache + tailnet API)";
          after = ["default.target"];
          wantedBy = ["default.target"];
          serviceConfig = {
            ExecStart = "${cdamuxPkg}/bin/cdamuxd";
            Restart = "on-failure";
            RestartSec = 3;
            Environment =
              [
                "PATH=%h/.local/bin:/run/current-system/sw/bin:/usr/bin:/bin"
              ]
              ++ lib.optional (cdamuxHome != null) "CDAMUX_HOME=${cdamuxHome}";
          };
        }
        // cond;
      }
    ))
    (lib.mkIf (
      config.cda.aitools.enable
      && config.cda.aitools.systemdUser.enable
      && config.cda.aitools.moshiHook.enable
    ) (
      let
        a = config.cda.aitools;
        moshiHookPkg = moshiHookFor a.moshiHook.version;
        hookTargetsArg = lib.concatStringsSep "," a.moshiHook.hookTargets;
        tokenFileArg = lib.escapeShellArg (
          if a.moshiHook.pairingTokenFile != null
          then toString a.moshiHook.pairingTokenFile
          else ""
        );
        cond =
          lib.optionalAttrs (a.systemdUser.conditionUser != null) {
            unitConfig.ConditionUser = a.systemdUser.conditionUser;
          };
        pairScript = pkgs.writeShellScript "moshi-hook-pair" ''
          set -euo pipefail
          export MOSHI_HOOK_SKIP_FIRST_RUN=1
          if ${moshiHookPkg}/bin/moshi-hook status --json | ${pkgs.jq}/bin/jq -e '.paired == true' >/dev/null; then
            exit 0
          fi
          token_file=${tokenFileArg}
          if [ -z "$token_file" ] || [ ! -f "$token_file" ]; then
            echo "moshi-hook: not paired — set pairingTokenFile or run aitools/scripts/moshi-hook-bootstrap.sh" >&2
            exit 0
          fi
          ${moshiHookPkg}/bin/moshi-hook pair --token "$(<"$token_file")" --store file
        '';
        installScript = pkgs.writeShellScript "moshi-hook-install-hooks" ''
          set -euo pipefail
          export MOSHI_HOOK_SKIP_FIRST_RUN=1
          ${moshiHookPkg}/bin/moshi-hook install --target ${lib.escapeShellArg hookTargetsArg}
        '';
      in {
        systemd.user.services.moshi-hook-pair = {
          description = "Pair moshi-hook with Moshi (when token file is present)";
          before = ["moshi-hook-install.service" "moshi-hook.service"];
          serviceConfig = {
            Type = "oneshot";
            RemainAfterExit = true;
            ExecStart = pairScript;
          };
        }
        // cond;

        systemd.user.services.moshi-hook-install = {
          description = "Install Moshi agent hooks (${hookTargetsArg})";
          after = ["moshi-hook-pair.service"];
          before = ["moshi-hook.service"];
          serviceConfig = {
            Type = "oneshot";
            RemainAfterExit = true;
            ExecStart = installScript;
          };
        }
        // cond;

        systemd.user.services.moshi-hook = {
          description = "Moshi agent hook daemon (mobile push / approvals)";
          after = ["network-online.target" "moshi-hook-install.service" "moshi-hook-pair.service"];
          requires = ["moshi-hook-install.service"];
          wants = ["network-online.target" "moshi-hook-pair.service"];
          wantedBy = ["default.target"];
          serviceConfig = {
            ExecStart = "${moshiHookPkg}/bin/moshi-hook serve";
            Restart = "on-failure";
            RestartSec = 3;
            Environment = ["MOSHI_HOOK_SKIP_FIRST_RUN=1"];
          };
        }
        // cond;
      }
    ))
    (lib.mkIf (
      config.cda.aitools.enable
      && config.cda.aitools.deploy.enable
      && config.cda.aitools.tmux.persist.enable
      && config.cda.aitools.user != null
    ) (
      let
        home = config.users.users.${config.cda.aitools.user}.home;
        user = config.cda.aitools.user;
      in {
        # Parent + resurrect: fix mode/owner on every boot (avoids root-owned ~/.local/share/tmux).
        systemd.tmpfiles.rules = [
          "d ${home}/.local/share/tmux 0755 ${user} users - -"
          "d ${home}/.local/share/tmux/resurrect 0755 ${user} users - -"
        ];
      }
    ))
  ];
}

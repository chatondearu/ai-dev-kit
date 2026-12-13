# Shared cda.aitools: options, packages, maid deploy, assertions.
{
  config,
  options,
  lib,
  pkgs,
  templates,
  cdamuxPkg,
  graphifyPkg,
  coolifyPkg,
  moshiHookFor,
  isDarwin,
  ...
}:
let
  optionsSchema = import ./common.nix {inherit lib;};
  a = config.cda.aitools;
  graphifyNix =
    a.graphify.enable
    && a.graphify.installMethod != "none"
    && (a.graphify.installMethod == "nix" || a.graphify.installMethod == "auto")
    && graphifyPkg != null;
  graphifyUv =
    a.graphify.enable
    && a.graphify.installMethod != "none"
    && (
      a.graphify.installMethod == "uv"
      || (a.graphify.installMethod == "auto" && graphifyPkg == null)
    );
  coolifyNix =
    a.coolify.enable
    && a.coolify.installMethod != "none"
    && (a.coolify.installMethod == "nix" || a.coolify.installMethod == "auto")
    && coolifyPkg != null;
  # Worktrees under a project root (`.orch/worktrees`) are covered by its prefix.
  trustRoots = lib.optionals a.trust.enable (
    [a.cdamux.projectsRoot]
    ++ a.trust.extraRoots
    ++ [
      (
        if a.cdamux.home != null
        then "${a.cdamux.home}/worktrees"
        else "~/.local/state/cdamux/worktrees"
      )
    ]
  );
  # direnv matches a prefix as a string: without the `/`, /x/dev also allows /x/dev-other.
  direnvPrefixes = map (r: lib.removeSuffix "/" r + "/") trustRoots;
in {
  options.cda.aitools = optionsSchema;

  config = lib.mkMerge [
    {
      assertions = [
        {
          assertion =
            !config.cda.aitools.enable
            || config.cda.aitools.installMethod != "brew"
            || isDarwin;
          message = "cda.aitools.installMethod = \"brew\" is only valid on Darwin.";
        }
        {
          assertion =
            !config.cda.aitools.enable
            || !(config.cda.aitools.cdamuxd.enable || config.cda.aitools.moshiHook.enable)
            || config.cda.aitools.user != null;
          message = "cda.aitools.user must be set when cdamuxd.enable or moshiHook.enable.";
        }
        {
          assertion =
            !config.cda.aitools.enable
            || !config.cda.aitools.cdamuxd.enable
            || cdamuxPkg != null
            || (isDarwin && config.cda.aitools.darwin.cdamuxdPath != "");
          message = "cdamuxd: need in-tree cdamux package or cda.aitools.darwin.cdamuxdPath.";
        }
        {
          assertion =
            !config.cda.aitools.enable
            || !config.cda.aitools.cdamux.hooks.enable
            || (config.cda.aitools.user != null && cdamuxPkg != null);
          message = "cda.aitools.cdamux.hooks.enable needs cda.aitools.user and the in-tree cdamux package.";
        }
        {
          assertion =
            !config.cda.aitools.enable
            || !config.cda.aitools.kissHooks.enable
            || config.cda.aitools.user != null;
          message = "cda.aitools.kissHooks.enable needs cda.aitools.user.";
        }
        {
          assertion =
            !config.cda.aitools.enable
            || !config.cda.aitools.deploy.enable
            || config.cda.aitools.user != null;
          message = "cda.aitools.user required when deploy.enable.";
        }
        {
          assertion =
            !config.cda.aitools.enable
            || !config.cda.aitools.deploy.enable
            || config.cda.aitools.cdamux.projectsRoot != "";
          message = "cda.aitools.cdamux.projectsRoot required when deploy.enable.";
        }
        {
          assertion =
            !config.cda.aitools.enable
            || !config.cda.aitools.trust.enable
            || config.cda.aitools.deploy.enable;
          message = "cda.aitools.trust.enable requires deploy.enable.";
        }
        {
          assertion =
            !config.cda.aitools.enable
            || !config.cda.aitools.tmux.persist.enable
            || config.cda.aitools.deploy.enable;
          message = "cda.aitools.tmux.persist requires deploy.enable.";
        }
        {
          assertion =
            !config.cda.aitools.enable
            || !config.cda.aitools.cdamux.navBind.enable
            || config.cda.aitools.deploy.enable;
          message = "cda.aitools.cdamux.navBind.enable requires deploy.enable.";
        }
        {
          assertion =
            !config.cda.aitools.enable
            || !config.cda.aitools.graphify.enable
            || config.cda.aitools.graphify.installMethod != "nix"
            || graphifyPkg != null;
          message = "cda.aitools.graphify.installMethod = \"nix\" needs the in-tree graphify package.";
        }
        {
          assertion =
            !config.cda.aitools.enable
            || !config.cda.aitools.graphify.enable
            || config.cda.aitools.graphify.installMethod == "none"
            || config.cda.aitools.user != null;
          message = "cda.aitools.user must be set when graphify.enable with installMethod != none.";
        }
        {
          assertion =
            !config.cda.aitools.enable
            || !config.cda.aitools.coolify.enable
            || config.cda.aitools.coolify.installMethod != "nix"
            || coolifyPkg != null;
          message = "cda.aitools.coolify.installMethod = \"nix\" needs the in-tree coolify-cli package.";
        }
      ];
    }
    (lib.mkIf config.cda.aitools.enable {
      environment.systemPackages =
        lib.optionals (a.enablePackages && a.installMethod != "none") [pkgs.tmux]
        ++ lib.optionals (
          a.enablePackages
          && (a.installMethod == "nix" || a.installMethod == "auto")
          && cdamuxPkg != null
        ) [cdamuxPkg]
        ++ lib.optionals a.moshiHook.enable [
          (moshiHookFor a.moshiHook.version)
          pkgs.jq
        ]
        ++ lib.optionals graphifyNix [graphifyPkg]
        ++ lib.optionals graphifyUv [pkgs.uv]
        # auto with a working nix package still ships uv so activation can fall back.
        ++ lib.optionals (a.graphify.enable && a.graphify.installMethod == "auto" && graphifyPkg != null) [pkgs.uv]
        ++ lib.optionals coolifyNix [coolifyPkg]
        ++ lib.optionals a.rtk.enable [(pkgs.callPackage ./rtk-package.nix {})];

      environment.variables = lib.mkMerge [
        (lib.mkIf (a.configRoot != null) {
          CDA_AITOOLS_HOME = a.configRoot;
        })
        (lib.mkIf (a.foamHome != null) {
          CDA_FOAM_HOME = a.foamHome;
        })
        (lib.mkIf (a.cdamux.home != null) {
          CDAMUX_HOME = a.cdamux.home;
        })
        (lib.mkIf a.rtk.enable {
          RTK_TELEMETRY_DISABLED = "1";
        })
        (lib.mkIf a.graphify.enable {
          CDA_GRAPHIFY = "1";
        })
        (lib.mkIf (a.coolify.enable && a.coolify.baseUrl != null) {
          COOLIFY_BASE_URL = a.coolify.baseUrl;
        })
      ];

      environment.etc = lib.mkIf (
        config.cda.aitools.enablePackages
        && isDarwin
        && config.cda.aitools.installMethod == "brew"
      ) {
        "cda-aitools/CDAMUX_BREW.txt".text = ''
          cda.aitools: installMethod=brew — build cdamux from ai-dev-kit:
            cd ai-dev-kit/cdamux && cargo install --path crates/cdamux-cli --path crates/cdamuxd
          Or use installMethod = "nix" / "auto" (default) for the in-tree package.
        '';
      };
    })
    (lib.mkIf (
      config.cda.aitools.enable
      && config.cda.aitools.deploy.enable
      && config.cda.aitools.user != null
    ) {
      users.users.${config.cda.aitools.user}.maid =
        import ./maid-deploy.nix {
          inherit lib pkgs templates;
          projectsRoot = config.cda.aitools.cdamux.projectsRoot;
          tmuxClipboard = config.cda.aitools.tmux.clipboard;
          tmuxPersist = config.cda.aitools.tmux.persist;
          navBind = config.cda.aitools.cdamux.navBind;
          inherit trustRoots;
          rtkEnable = config.cda.aitools.rtk.enable;
        };
    })
    # NixOS programs.direnv sets DIRENV_CONFIG=/etc/direnv, so direnv ignores the user
    # ~/.config/direnv/direnv.toml written above (#580): feed the system file too.
    # Hosts without that option (nix-darwin) skip it.
    (lib.optionalAttrs (options ? programs.direnv) {
      programs.direnv.settings.whitelist.prefix = lib.mkIf (
        a.enable
        && a.deploy.enable
        && a.user != null
        && a.trust.enable
        && config.programs.direnv.enable
      ) direnvPrefixes;
    })
  ];
}

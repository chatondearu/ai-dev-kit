# Maid file.* fragments for cda.aitools config deploy (imported by module).
{
  lib,
  pkgs,
  templates,
  projectsRoot,
  tmuxClipboard,
  tmuxPersist,
  navBind ? {enable = false;},
  # Directories mise and direnv trust (cda.aitools.trust); empty: neither file is written.
  trustRoots ? [],
  # cda.aitools.rtk.enable: render the rtk user config (ADR-019).
  rtkEnable ? false,
}:
let
  configToml =
    pkgs.writeText "cdamux-config.toml" (
      builtins.replaceStrings ["@PROJECTS_ROOT@"] [projectsRoot] (
        builtins.readFile "${templates}/cdamux/config.toml"
      )
    );

  tmuxHomeExtra =
    {
      darwin = "";
      wayland = ''
        bind -T copy-mode MouseDragEnd1Pane send-keys -X copy-pipe-and-cancel "wl-copy -n"
        bind -T copy-mode-vi MouseDragEnd1Pane send-keys -X copy-pipe-and-cancel "wl-copy -n"
        bind -T copy-mode-vi y send-keys -X copy-pipe-and-cancel "wl-copy -n"
      '';
      none = "";
    }
    .${tmuxClipboard};

  resurrectPlugin = "${pkgs.tmuxPlugins.resurrect}/share/tmux-plugins/resurrect";
  continuumPlugin = "${pkgs.tmuxPlugins.continuum}/share/tmux-plugins/continuum";

  persistBody =
    builtins.replaceStrings ["@CONTINUUM_SAVE_INTERVAL@"] [(toString tmuxPersist.saveInterval)] (
      builtins.readFile "${templates}/tmux-persist.conf"
    )
    + "\n"
    + "run-shell '${resurrectPlugin}/resurrect.tmux'\n"
    + "run-shell '${continuumPlugin}/continuum.tmux'\n";

  navBindBody =
    if navBind.enable then
      "\n\n" + builtins.readFile "${templates}/tmux-nav-bind.conf"
    else
      "";

  baseBody = builtins.readFile "${templates}/tmux.conf" + navBindBody;

  tmuxConfSource =
    if tmuxPersist.enable then
      pkgs.writeText "tmux.conf" (baseBody + "\n\n" + persistBody)
    else if navBind.enable then
      pkgs.writeText "tmux.conf" baseBody
    else
      "${templates}/tmux.conf";
in {
  file.home.".tmux.conf".text = ''
    # Managed by cda.aitools (ai-dev-kit)
    source-file ~/.config/cda-aitools/tmux.conf
    ${tmuxHomeExtra}
  '';

  file.xdg_config =
    {
      "cda-aitools/tmux.conf".source = tmuxConfSource;
      "cdamux/config.toml".source = configToml;
    }
    // lib.optionalAttrs rtkEnable {
      "rtk/config.toml".text = ''
        # Managed by cda.aitools.rtk (ai-dev-kit)
        [display]
        pro_hint = false

        [retriever]
        mode = "disabled"

        [telemetry]
        enabled = false
      '';
    }
    // lib.optionalAttrs (trustRoots != []) {
      # A JSON array of strings is a valid TOML array.
      "mise/conf.d/cda-trusted.toml".text = ''
        # Managed by cda.aitools.trust (ai-dev-kit)
        [settings]
        trusted_config_paths = ${builtins.toJSON trustRoots}
      '';
      # direnv matches a prefix as a string: without the `/`, /x/dev also allows /x/dev-other.
      "direnv/direnv.toml".text = ''
        # Managed by cda.aitools.trust (ai-dev-kit)
        [whitelist]
        prefix = ${builtins.toJSON (map (r: lib.removeSuffix "/" r + "/") trustRoots)}
      '';
    };
}

#!/usr/bin/env bash
# aitools nix hygiene + graphify option schema eval (network only for optional package build).
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"

echo "== bash -n bootstrap scripts =="
bash -n "$ROOT/aitools/scripts/moshi-hook-bootstrap.sh"
bash -n "$ROOT/aitools/scripts/graphify-activate.sh"

if ! command -v nix >/dev/null; then
  echo "SKIP: nix not found"
  exit 0
fi

echo "== flake packages has no moshi-hook =="
nix eval --impure --expr "
  let
    flake = builtins.getFlake \"git+file://$ROOT\";
    system = builtins.currentSystem;
  in
    assert !(flake.packages.\${system} ? moshi-hook);
    \"ok\"
"

echo "== graphify option schema =="
nix eval --impure --expr "
  let
    flake = builtins.getFlake \"git+file://$ROOT\";
    pkgs = import flake.inputs.nixpkgs { system = builtins.currentSystem; };
    lib = pkgs.lib;
    schema = import $ROOT/aitools/nix/common.nix { inherit lib; };
  in
    assert schema ? graphify;
    assert schema.graphify ? enable;
    assert schema.graphify ? installMethod;
    assert schema.graphify ? claudeConfigDir;
    assert !(schema.graphify ? hooks);
    assert schema ? foamHome;
    \"ok\"
"

echo "== graphify module on/off (nixos + darwin) =="
# Stub host options so we can eval nixosModules/darwinModules without a full
# NixOS or nix-darwin system (flake has no nix-darwin input).
nix eval --impure --expr "
  let
    flake = builtins.getFlake \"git+file://$ROOT\";
    lib = flake.inputs.nixpkgs.lib;
    system = builtins.currentSystem;
    pkgs = import flake.inputs.nixpkgs { inherit system; };
    stub = {
      options = {
        assertions = lib.mkOption { type = lib.types.listOf lib.types.unspecified; default = []; };
        warnings = lib.mkOption { type = lib.types.listOf lib.types.str; default = []; };
        environment.systemPackages = lib.mkOption { type = lib.types.listOf lib.types.package; default = []; };
        environment.variables = lib.mkOption {
          type = lib.types.attrsOf (lib.types.nullOr (lib.types.oneOf [ lib.types.str (lib.types.listOf lib.types.str) ]));
          default = {};
        };
        environment.sessionVariables = lib.mkOption {
          type = lib.types.attrsOf (lib.types.nullOr (lib.types.oneOf [ lib.types.str (lib.types.listOf lib.types.str) ]));
          default = {};
        };
        environment.etc = lib.mkOption { type = lib.types.attrsOf lib.types.unspecified; default = {}; };
        users.users = lib.mkOption {
          type = lib.types.attrsOf (lib.types.submodule {
            options = {
              maid = lib.mkOption { type = lib.types.unspecified; default = null; };
              home = lib.mkOption { type = lib.types.str; default = \"/home/tester\"; };
            };
          });
          default = {};
        };
        systemd.user.services = lib.mkOption { type = lib.types.attrsOf lib.types.unspecified; default = {}; };
        systemd.tmpfiles.rules = lib.mkOption { type = lib.types.listOf lib.types.str; default = []; };
        programs.mosh.enable = lib.mkOption { type = lib.types.bool; default = false; };
        launchd.user.agents = lib.mkOption { type = lib.types.attrsOf lib.types.unspecified; default = {}; };
      };
      config._module.args.pkgs = pkgs;
    };
    evalPlatform = { isDarwin, graphifyEnable }:
      let
        mod = if isDarwin then flake.darwinModules.cdaAitools else flake.nixosModules.cdaAitools;
        eval = lib.evalModules {
          modules = [
            stub
            mod
            {
              cda.aitools = {
                enable = true;
                user = \"tester\";
                enablePackages = true;
                installMethod = \"none\";
                graphify.enable = graphifyEnable;
                graphify.installMethod = \"nix\";
                graphify.claudeConfigDir = \"/cfg/claude\";
              };
            }
          ];
        };
        failed = builtins.filter (a: !(a.assertion)) eval.config.assertions;
        pkgsNames = map (p: p.pname or p.name or \"?\") eval.config.environment.systemPackages;
        hasGraphifyPkg = builtins.any (n: lib.hasInfix \"graphify\" n) pkgsNames;
        hasEnv = (eval.config.environment.variables.CDA_GRAPHIFY or null) == \"1\";
        hasLinuxUnit = eval.config.systemd.user.services ? cda-graphify-install;
        hasDarwinUnit = eval.config.launchd.user.agents ? cda-graphify-install;
        hasUnit = if isDarwin then hasDarwinUnit else hasLinuxUnit;
        # nix-darwin types ProgramArguments as listOf str (the stub does not).
        darwinArgsAreStrings = !hasDarwinUnit
          || builtins.all builtins.isString eval.config.launchd.user.agents.cda-graphify-install.serviceConfig.ProgramArguments;
      in
        assert failed == [];
        assert hasEnv == graphifyEnable;
        assert hasGraphifyPkg == graphifyEnable;
        assert hasUnit == graphifyEnable;
        assert hasLinuxUnit == (!isDarwin && graphifyEnable);
        assert hasDarwinUnit == (isDarwin && graphifyEnable);
        assert darwinArgsAreStrings;
        \"ok\";
    # Units do not inherit the login shell: activation must carry CLAUDE_CONFIG_DIR.
    activateScript = import $ROOT/aitools/nix/graphify-activation.nix {
      inherit pkgs lib;
      graphifyPkg = null;
      pathTail = \"/usr/bin:/bin\";
      a.graphify = { installMethod = \"none\"; claudeConfigDir = \"/cfg/claude\"; };
    };
  in
    assert lib.hasInfix \"CLAUDE_CONFIG_DIR=/cfg/claude\" activateScript.text;
    assert evalPlatform { isDarwin = false; graphifyEnable = false; } == \"ok\";
    assert evalPlatform { isDarwin = false; graphifyEnable = true; } == \"ok\";
    assert evalPlatform { isDarwin = true; graphifyEnable = false; } == \"ok\";
    assert evalPlatform { isDarwin = true; graphifyEnable = true; } == \"ok\";
    \"ok\"
"

echo "== cdamux hooks module on/off (nixos + darwin) =="
# Same host-option stub idea as above; off by default, unit only when enabled.
nix eval --impure --expr "
  let
    flake = builtins.getFlake \"git+file://$ROOT\";
    lib = flake.inputs.nixpkgs.lib;
    pkgs = import flake.inputs.nixpkgs { system = builtins.currentSystem; };
    any = lib.mkOption { type = lib.types.attrsOf lib.types.unspecified; default = {}; };
    stub = {
      options = {
        assertions = lib.mkOption { type = lib.types.listOf lib.types.unspecified; default = []; };
        environment.systemPackages = lib.mkOption { type = lib.types.listOf lib.types.package; default = []; };
        environment.variables = any;
        environment.sessionVariables = any;
        environment.etc = any;
        users.users = any;
        systemd.user.services = any;
        systemd.tmpfiles.rules = lib.mkOption { type = lib.types.listOf lib.types.str; default = []; };
        programs.mosh.enable = lib.mkOption { type = lib.types.bool; default = false; };
        launchd.user.agents = any;
      };
      config._module.args.pkgs = pkgs;
    };
    evalPlatform = { isDarwin, hooks, kiss ? false }:
      let
        mod = if isDarwin then flake.darwinModules.cdaAitools else flake.nixosModules.cdaAitools;
        cfg = (lib.evalModules {
          modules = [ stub mod {
            cda.aitools = { enable = true; user = \"tester\"; installMethod = \"none\"; kissHooks.enable = kiss; }
              // lib.optionalAttrs hooks { cdamux.hooks = { enable = true; claudeConfigDir = \"/cfg/claude\"; }; };
          } ];
        }).config;
        units = if isDarwin then cfg.launchd.user.agents else cfg.systemd.user.services;
        unit = units.cda-cdamux-hooks;
        # NixOS ExecStart is the script derivation (stub keeps it): read .text, no build.
        text = unit.serviceConfig.ExecStart.text;
        linuxOn = !isDarwin && (hooks || kiss);
      in
        assert builtins.filter (a: !(a.assertion)) cfg.assertions == [];
        assert (units ? cda-cdamux-hooks) == (hooks || kiss);
        # nix-darwin types ProgramArguments as listOf str (the stub does not).
        assert !(hooks || kiss) || !isDarwin || builtins.all builtins.isString unit.serviceConfig.ProgramArguments;
        # One unit, both writers in order: cdamux, then kiss.
        assert !linuxOn || lib.hasInfix \"cdamux-hooks wire\" text == hooks;
        assert !linuxOn || lib.hasInfix \"kiss-hooks wire\" text == kiss;
        \"ok\";
    # Units do not inherit the login shell: activation must carry CLAUDE_CONFIG_DIR.
    script = import $ROOT/aitools/nix/cdamux-hooks-activation.nix {
      inherit pkgs lib;
      cdamuxPkg = \"/pkg\";
      a.cdamux.hooks.claudeConfigDir = \"/cfg/claude\";
    };
  in
    assert lib.hasInfix \"CLAUDE_CONFIG_DIR=/cfg/claude\" script.text;
    assert lib.hasInfix \"/pkg/bin/cdamux-hooks wire\" script.text;
    assert evalPlatform { isDarwin = false; hooks = false; } == \"ok\";
    assert evalPlatform { isDarwin = false; hooks = true; } == \"ok\";
    assert evalPlatform { isDarwin = true; hooks = false; } == \"ok\";
    assert evalPlatform { isDarwin = true; hooks = true; } == \"ok\";
    assert evalPlatform { isDarwin = false; hooks = false; kiss = true; } == \"ok\";
    assert evalPlatform { isDarwin = false; hooks = true; kiss = true; } == \"ok\";
    assert evalPlatform { isDarwin = true; hooks = false; kiss = true; } == \"ok\";
    assert evalPlatform { isDarwin = true; hooks = true; kiss = true; } == \"ok\";
    \"ok\"
"

echo "== kissHooks activation script: build, run on a temp config, proof prints nothing =="
# The plan's proof (PLAN-kit-single-source) on checkout-path settings. Never the live config.
KH="$(mktemp -d "${TMPDIR:-/tmp}/cda-test-kiss-hooks.XXXXXX")"
printf '{"statusLine":{"type":"command","command":"bash /kit/skills/quality/cda-kiss/hooks/kiss-statusline.sh"},"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"node /kit/skills/quality/cda-kiss/hooks/activate.js"}]}]}}\n' >"$KH/settings.json"
KH_SCRIPT="$(nix build --no-link --print-out-paths --impure --expr "
  let
    flake = builtins.getFlake \"git+file://$ROOT\";
    pkgs = import flake.inputs.nixpkgs { system = builtins.currentSystem; };
  in import $ROOT/aitools/nix/cdamux-hooks-activation.nix {
    inherit pkgs;
    lib = pkgs.lib;
    cdamuxPkg = null;
    kissHooksPkg = flake.packages.\${builtins.currentSystem}.kiss-hooks;
    a.cdamux.hooks.claudeConfigDir = \"$KH\";
  }
")"
HOME="$KH" bash "$KH_SCRIPT" >/dev/null
test -z "$(jq -r '(.. | .command? // empty)' "$KH/settings.json" | grep -v /nix/store/)"
test "$(jq '[.. | .command? // empty | strings | select(contains("cda-kiss/hooks"))] | length' "$KH/settings.json")" = 4
rm -rf "$KH"

echo "== cdamux navBind schema + maid template =="
nix eval --impure --expr "
  let
    flake = builtins.getFlake \"git+file://$ROOT\";
    pkgs = import flake.inputs.nixpkgs { system = builtins.currentSystem; };
    lib = pkgs.lib;
    schema = import $ROOT/aitools/nix/common.nix { inherit lib; };
    templates = $ROOT/aitools/templates;
    mkDeploy = nav: import $ROOT/aitools/nix/maid-deploy.nix {
      inherit lib pkgs templates;
      projectsRoot = \"/dev\";
      tmuxClipboard = \"none\";
      tmuxPersist = { enable = false; saveInterval = 15; };
      navBind = { enable = nav; };
    };
    offSrc = (mkDeploy false).file.xdg_config.\"cda-aitools/tmux.conf\".source;
    onSrc = (mkDeploy true).file.xdg_config.\"cda-aitools/tmux.conf\".source;
    offText = builtins.readFile offSrc;
    onText = builtins.readFile onSrc;
    bind = \"bind-key -n M-n run-shell \\\"cdamux nav --client '#{client_name}'\\\"\";
  in
    assert schema.cdamux ? navBind;
    assert schema.cdamux.navBind ? enable;
    assert !(lib.hasInfix \"M-n\" offText);
    assert lib.hasInfix bind onText;
    \"ok\"
"

echo "== cdamux.home exports CDAMUX_HOME (nixos + darwin) =="
nix eval --impure --expr "
  let
    flake = builtins.getFlake \"git+file://$ROOT\";
    lib = flake.inputs.nixpkgs.lib;
    pkgs = import flake.inputs.nixpkgs { system = builtins.currentSystem; };
    any = lib.mkOption { type = lib.types.attrsOf lib.types.unspecified; default = {}; };
    stub = {
      options = {
        assertions = lib.mkOption { type = lib.types.listOf lib.types.unspecified; default = []; };
        environment.systemPackages = lib.mkOption { type = lib.types.listOf lib.types.package; default = []; };
        environment.variables = any;
        environment.sessionVariables = any;
        environment.etc = any;
        users.users = any;
        systemd.user.services = any;
        systemd.tmpfiles.rules = lib.mkOption { type = lib.types.listOf lib.types.str; default = []; };
        programs.mosh.enable = lib.mkOption { type = lib.types.bool; default = false; };
        launchd.user.agents = any;
      };
      config._module.args.pkgs = pkgs;
    };
    evalHome = { isDarwin, home }:
      let
        mod = if isDarwin then flake.darwinModules.cdaAitools else flake.nixosModules.cdaAitools;
        cfg = (lib.evalModules {
          modules = [ stub mod {
            cda.aitools = {
              enable = true;
              user = \"tester\";
              installMethod = \"none\";
              cdamux.home = home;
            };
          } ];
        }).config;
        got = cfg.environment.variables.CDAMUX_HOME or null;
      in
        assert builtins.filter (a: !(a.assertion)) cfg.assertions == [];
        assert got == home;
        assert isDarwin || (cfg.environment.sessionVariables.CDAMUX_HOME or null) == home;
        \"ok\";
    schema = import $ROOT/aitools/nix/common.nix { inherit lib; };
    script = import $ROOT/aitools/nix/cdamux-hooks-activation.nix {
      inherit pkgs lib;
      cdamuxPkg = \"/pkg\";
      a.cdamux = { home = \"/cda/cdamux\"; hooks.claudeConfigDir = null; };
    };
  in
    assert schema.cdamux ? home;
    assert lib.hasInfix \"CDAMUX_HOME=/cda/cdamux\" script.text;
    assert evalHome { isDarwin = false; home = null; } == \"ok\";
    assert evalHome { isDarwin = false; home = \"/cda/cdamux\"; } == \"ok\";
    assert evalHome { isDarwin = true; home = null; } == \"ok\";
    assert evalHome { isDarwin = true; home = \"/cda/cdamux\"; } == \"ok\";
    \"ok\"
"

echo "== trust: off by default; on, only projectsRoot + extraRoots + worktrees =="
nix eval --impure --expr "
  let
    flake = builtins.getFlake \"git+file://$ROOT\";
    lib = flake.inputs.nixpkgs.lib;
    pkgs = import flake.inputs.nixpkgs { system = builtins.currentSystem; };
    any = lib.mkOption { type = lib.types.attrsOf lib.types.unspecified; default = {}; };
    stub = {
      options = {
        assertions = lib.mkOption { type = lib.types.listOf lib.types.unspecified; default = []; };
        environment.systemPackages = lib.mkOption { type = lib.types.listOf lib.types.package; default = []; };
        environment.variables = any;
        environment.sessionVariables = any;
        environment.etc = any;
        users.users = any;
        systemd.user.services = any;
        systemd.tmpfiles.rules = lib.mkOption { type = lib.types.listOf lib.types.str; default = []; };
        programs.mosh.enable = lib.mkOption { type = lib.types.bool; default = false; };
        launchd.user.agents = any;
      };
      config._module.args.pkgs = pkgs;
    };
    files = trust: home:
      let
        cfg = (lib.evalModules {
          modules = [ stub flake.nixosModules.cdaAitools {
            cda.aitools = {
              enable = true;
              user = \"tester\";
              installMethod = \"none\";
              deploy.enable = true;
              cdamux.projectsRoot = \"/own/dev\";
              cdamux.home = home;
              inherit trust;
            };
          } ];
        }).config;
      in
        assert builtins.filter (a: !(a.assertion)) cfg.assertions == [];
        cfg.users.users.tester.maid.file.xdg_config;
    toml = f: name: builtins.fromTOML f.\${name}.text;
    off = files {} null;
    on = files { enable = true; extraRoots = [ \"/own/other\" ]; } \"/own/cdamux\";
    default = files { enable = true; } null;
    want = [ \"/own/dev\" \"/own/other\" \"/own/cdamux/worktrees\" ];
  in
    assert !(off ? \"mise/conf.d/cda-trusted.toml\");
    assert !(off ? \"direnv/direnv.toml\");
    assert (toml on \"mise/conf.d/cda-trusted.toml\").settings.trusted_config_paths == want;
    assert (toml on \"direnv/direnv.toml\").whitelist.prefix == map (r: r + \"/\") want;
    assert (toml default \"direnv/direnv.toml\").whitelist.prefix
      == [ \"/own/dev/\" \"~/.local/state/cdamux/worktrees/\" ];
    \"ok\"
"

echo "== trust: NixOS programs.direnv gets the whitelist too (#580) =="
nix eval --impure --expr "
  let
    flake = builtins.getFlake \"git+file://$ROOT\";
    lib = flake.inputs.nixpkgs.lib;
    pkgs = import flake.inputs.nixpkgs { system = builtins.currentSystem; };
    any = lib.mkOption { type = lib.types.attrsOf lib.types.unspecified; default = {}; };
    stub = {
      options = {
        assertions = lib.mkOption { type = lib.types.listOf lib.types.unspecified; default = []; };
        environment.systemPackages = lib.mkOption { type = lib.types.listOf lib.types.package; default = []; };
        environment.variables = any;
        environment.sessionVariables = any;
        environment.etc = any;
        users.users = any;
        systemd.user.services = any;
        systemd.tmpfiles.rules = lib.mkOption { type = lib.types.listOf lib.types.str; default = []; };
        programs.mosh.enable = lib.mkOption { type = lib.types.bool; default = false; };
        programs.direnv.enable = lib.mkOption { type = lib.types.bool; default = false; };
        programs.direnv.settings = lib.mkOption { type = (pkgs.formats.toml {}).type; default = {}; };
        launchd.user.agents = any;
      };
      config._module.args.pkgs = pkgs;
    };
    prefix = direnv: trust:
      lib.sort (x: y: x < y) (lib.evalModules {
        modules = [ stub flake.nixosModules.cdaAitools {
          programs.direnv.enable = direnv;
          programs.direnv.settings.whitelist.prefix = [ \"/mine/\" ];
          cda.aitools = {
            enable = true;
            user = \"tester\";
            installMethod = \"none\";
            deploy.enable = true;
            cdamux.projectsRoot = \"/own/dev\";
            cdamux.home = \"/own/cdamux\";
            inherit trust;
          };
        } ];
      }).config.programs.direnv.settings.whitelist.prefix;
  in
    assert prefix true { enable = true; } == [ \"/mine/\" \"/own/cdamux/worktrees/\" \"/own/dev/\" ];
    assert prefix false { enable = true; } == [ \"/mine/\" ];
    assert prefix true {} == [ \"/mine/\" ];
    \"ok\"
"

echo "== coolify module on/off =="
nix eval --impure --expr "
  let
    flake = builtins.getFlake \"git+file://$ROOT\";
    lib = flake.inputs.nixpkgs.lib;
    pkgs = import flake.inputs.nixpkgs { system = builtins.currentSystem; };
    any = lib.mkOption { type = lib.types.attrsOf lib.types.unspecified; default = {}; };
    stub = {
      options = {
        assertions = lib.mkOption { type = lib.types.listOf lib.types.unspecified; default = []; };
        environment.systemPackages = lib.mkOption { type = lib.types.listOf lib.types.package; default = []; };
        environment.variables = any;
        environment.sessionVariables = any;
        environment.etc = any;
        users.users = any;
        systemd.user.services = any;
        systemd.tmpfiles.rules = lib.mkOption { type = lib.types.listOf lib.types.str; default = []; };
        programs.mosh.enable = lib.mkOption { type = lib.types.bool; default = false; };
        launchd.user.agents = any;
      };
      config._module.args.pkgs = pkgs;
    };
    evalCoolify = enable:
      let
        cfg = (lib.evalModules {
          modules = [ stub flake.nixosModules.cdaAitools {
            cda.aitools = {
              enable = true;
              user = \"tester\";
              installMethod = \"none\";
              coolify.enable = enable;
              coolify.installMethod = \"nix\";
              coolify.baseUrl = if enable then \"https://coolify.example.com\" else null;
            };
          } ];
        }).config;
        names = map (p: p.pname or p.name or \"?\") cfg.environment.systemPackages;
        hasCli = builtins.any (n: lib.hasInfix \"coolify\" n) names;
        hasUrl = (cfg.environment.variables.COOLIFY_BASE_URL or null) == \"https://coolify.example.com\";
      in
        assert builtins.filter (a: !(a.assertion)) cfg.assertions == [];
        assert hasCli == enable;
        assert hasUrl == enable;
        \"ok\";
  in
    assert evalCoolify false == \"ok\";
    assert evalCoolify true == \"ok\";
    \"ok\"
"

echo "== rtk module on/off (nixos + darwin; eval only) =="
nix eval --impure --expr "
  let
    flake = builtins.getFlake \"git+file://$ROOT\";
    lib = flake.inputs.nixpkgs.lib;
    pkgs = import flake.inputs.nixpkgs {
      system = builtins.currentSystem;
      config.allowUnfreePredicate = p: lib.getName p == \"rtk\";
    };
    any = lib.mkOption { type = lib.types.attrsOf lib.types.unspecified; default = {}; };
    stub = {
      options = {
        assertions = lib.mkOption { type = lib.types.listOf lib.types.unspecified; default = []; };
        environment.systemPackages = lib.mkOption { type = lib.types.listOf lib.types.package; default = []; };
        environment.variables = any;
        environment.sessionVariables = any;
        environment.etc = any;
        users.users = any;
        systemd.user.services = any;
        systemd.tmpfiles.rules = lib.mkOption { type = lib.types.listOf lib.types.str; default = []; };
        programs.mosh.enable = lib.mkOption { type = lib.types.bool; default = false; };
        launchd.user.agents = any;
      };
      config._module.args.pkgs = pkgs;
    };
    check = mod: rtk:
      let
        cfg = (lib.evalModules {
          modules = [ stub mod { cda.aitools = { enable = true; user = \"tester\"; installMethod = \"none\"; inherit rtk; }; } ];
        }).config;
        found = builtins.filter (p: (p.pname or \"\") == \"rtk\") cfg.environment.systemPackages;
        on = rtk.enable or false;
      in
        assert builtins.length found == (if on then 1 else 0);
        assert !on || (builtins.head found).drvPath != \"\";
        assert (cfg.environment.variables.RTK_TELEMETRY_DISABLED or null) == (if on then \"1\" else null);
        \"ok\";
    mods = [ flake.nixosModules.cdaAitools flake.darwinModules.cdaAitools ];
  in
    assert builtins.all (m: check m {} == \"ok\" && check m { enable = true; } == \"ok\") mods;
    assert flake.packages.\${builtins.currentSystem}.rtk.drvPath != \"\";
    \"ok\"
"

echo "== rtk config: rendered only with rtk.enable + deploy.enable (nixos + darwin) =="
nix eval --impure --expr "
  let
    flake = builtins.getFlake \"git+file://$ROOT\";
    lib = flake.inputs.nixpkgs.lib;
    pkgs = import flake.inputs.nixpkgs { system = builtins.currentSystem; };
    any = lib.mkOption { type = lib.types.attrsOf lib.types.unspecified; default = {}; };
    stub = {
      options = {
        assertions = lib.mkOption { type = lib.types.listOf lib.types.unspecified; default = []; };
        environment.systemPackages = lib.mkOption { type = lib.types.listOf lib.types.package; default = []; };
        environment.variables = any;
        environment.sessionVariables = any;
        environment.etc = any;
        users.users = any;
        systemd.user.services = any;
        systemd.tmpfiles.rules = lib.mkOption { type = lib.types.listOf lib.types.str; default = []; };
        programs.mosh.enable = lib.mkOption { type = lib.types.bool; default = false; };
        launchd.user.agents = any;
      };
      config._module.args.pkgs = pkgs;
    };
    files = mod: rtk:
      let
        cfg = (lib.evalModules {
          modules = [ stub mod {
            cda.aitools = {
              enable = true;
              user = \"tester\";
              installMethod = \"none\";
              deploy.enable = true;
              cdamux.projectsRoot = \"/own/dev\";
              inherit rtk;
            };
          } ];
        }).config;
      in
        assert builtins.filter (a: !(a.assertion)) cfg.assertions == [];
        cfg.users.users.tester.maid.file.xdg_config;
    check = mod:
      assert !(files mod {} ? \"rtk/config.toml\");
      assert builtins.fromTOML (files mod { enable = true; }).\"rtk/config.toml\".text == {
        display.pro_hint = false;
        retriever.mode = \"disabled\";
        telemetry.enabled = false;
      };
      true;
  in
    assert check flake.nixosModules.cdaAitools;
    assert check flake.darwinModules.cdaAitools;
    \"ok\"
"

echo "== browserQA module on/off (eval only; 'nix flake check' builds it) =="
nix eval --raw "git+file://$ROOT#checks.x86_64-linux.browser-qa.drvPath" >/dev/null

echo "== graphify package parses =="
nix-instantiate --parse "$ROOT/aitools/nix/graphify-package.nix" >/dev/null
nix-instantiate --parse "$ROOT/aitools/nix/graphify-activation.nix" >/dev/null
nix-instantiate --parse "$ROOT/aitools/nix/coolify-cli-package.nix" >/dev/null

echo "== graphify-activate isolated (symlink CLAUDE.md + throwaway cwd) =="
# Never touch live maintainer config (AGENTS.md gotcha).
FAKE="$(mktemp -d "${TMPDIR:-/tmp}/cda-test-graphify-activate.XXXXXX")"
KIT="$FAKE/kit"
mkdir -p "$KIT/claude" "$FAKE/home" "$FAKE/xdg" "$FAKE/cursor" "$FAKE/cwd"
printf '# kit CLAUDE.md\n' >"$KIT/claude/CLAUDE.md"
KIT_BEFORE="$(cat "$KIT/claude/CLAUDE.md")"
printf '# cwd CLAUDE.md\n' >"$FAKE/cwd/CLAUDE.md"
CWD_BEFORE="$(cat "$FAKE/cwd/CLAUDE.md")"
mkdir -p "$FAKE/claude"
ln -s "$KIT/claude/CLAUDE.md" "$FAKE/claude/CLAUDE.md"
GF_BIN="$(nix build --no-link --print-out-paths "$ROOT#graphify")/bin"
(
  export HOME="$FAKE/home"
  export CLAUDE_CONFIG_DIR="$FAKE/claude"
  export XDG_CONFIG_HOME="$FAKE/xdg"
  export CURSOR_HOME="$FAKE/cursor"
  export PATH="$GF_BIN:$PATH"
  cd "$FAKE/cwd"
  bash "$ROOT/aitools/scripts/graphify-activate.sh"
)
test -f "$FAKE/claude/skills/graphify/SKILL.md"
test -L "$FAKE/claude/CLAUDE.md"
test "$(cat "$KIT/claude/CLAUDE.md")" = "$KIT_BEFORE"
test "$(cat "$FAKE/cwd/CLAUDE.md")" = "$CWD_BEFORE"
rm -rf "$FAKE"

# Optional heavy build (PyPI); skip unless CDA_TEST_AITOOLS_BUILD=1.
# moshi-hook is not a flake package (dead CDN); do not nix build it here.
if [ "${CDA_TEST_AITOOLS_BUILD:-0}" = "1" ]; then
  system="$(nix eval --impure --raw --expr builtins.currentSystem)"
  echo "== build graphify package ($system) =="
  nix build --no-link "$ROOT#packages.$system.graphify" -L
fi

echo "ok"

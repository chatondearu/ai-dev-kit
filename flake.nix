{
  description = "ai-dev-kit — shareable AI/dev config (Cursor skills, rules, agents, plugins) for Cursor/Claude/Codex/VSCode, delivered via nix-maid or install.sh";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    nix-maid.url = "github:viperML/nix-maid";
  };

  outputs = {self, nixpkgs, nix-maid}:
    let
      systems = ["x86_64-linux" "aarch64-linux" "x86_64-darwin" "aarch64-darwin"];
      # Null for a source that is not a Git checkout: cdamux then says "commit unknown".
      commit = self.rev or self.dirtyRev or null;
      aitoolsModule = entry: {
        imports = [entry];
        cda.aitools.cdamux.commit = nixpkgs.lib.mkDefault commit;
      };
      forAllSystems = f:
        nixpkgs.lib.genAttrs systems (
          system:
            let
              pkgs = import nixpkgs {inherit system;};
            in
            f pkgs
        );
    in {
      lib.maidConfig = import ./nix/maid.nix;

      packages = forAllSystems (pkgs: rec {
        default = nix-maid pkgs (import ./nix/maid.nix {});
        activate = default;
        cdamux = pkgs.callPackage ./cdamux/nix/package.nix {inherit commit;};
        # The worker guards alone (PRD-533): installable without cdamux.
        cda-hook = pkgs.callPackage ./cdamux/nix/cda-hook.nix {};
        kiss-hooks = pkgs.callPackage ./aitools/nix/kiss-hooks-package.nix {};
        graphify = pkgs.callPackage ./aitools/nix/graphify-package.nix {};
        coolify-cli = pkgs.callPackage ./aitools/nix/coolify-cli-package.nix {};
        # The full edition is partly BUSL-1.1 (unfree for nixpkgs): allow this one only.
        rtk = (import nixpkgs {
          inherit (pkgs.stdenv.hostPlatform) system;
          config.allowUnfreePredicate = p: nixpkgs.lib.getName p == "rtk";
        }).callPackage ./aitools/nix/rtk-package.nix {};
      });

      devShells = forAllSystems (pkgs: {
        # Tooling for scripts/verify.sh (util-linux: setsid, absent on macOS).
        default = pkgs.mkShell {
          packages = with pkgs; [bash jq gh git cargo rustc tmux flock nodejs util-linux];
        };
      });

      nixosModules.default = {config, lib, ...}: let
        cfg = config.aiDevKit;
      in {
        imports = [nix-maid.nixosModules.default];

        options.aiDevKit = {
          enable = lib.mkEnableOption "ai-dev-kit agent assets (skills, rules, agents, plugins)";
          user = lib.mkOption {
            type = lib.types.str;
            description = "User to install the assets for.";
          };
          repoPath = lib.mkOption {
            type = lib.types.str;
            default = "{{home}}/dev/chatondearu/ai-dev-kit";
            description = "Path to the checked-out ai-dev-kit repo ({{home}} mustache allowed).";
          };
          tools = lib.mkOption {
            type = lib.types.listOf (lib.types.enum ["cursor" "claude" "opencode" "agents" "antigravity"]);
            default = ["cursor"];
            description = "Agents to feed the shared skills into.";
          };
        };

        config = lib.mkIf cfg.enable {
          users.users.${cfg.user}.maid =
            let
              dirFor = t: {
                cursor = ".cursor/skills";
                claude = ".claude/skills";
                opencode = ".config/opencode/skills";
                agents = ".agents/skills";
                antigravity = ".gemini/config/skills";
              }.${t};
            in
            import ./nix/maid.nix {
              inherit (cfg) repoPath;
              skillDirs = map dirFor cfg.tools;
            };
        };
      };

      # Standalone: hosts that only import cdaAitools can opt in without nix-maid.
      nixosModules.browserQA = ./nix/browser-qa.nix;
      checks.x86_64-linux.browser-qa = import ./nix/browser-qa-check.nix {
        inherit nixpkgs;
        system = "x86_64-linux";
      };

      nixosModules.cdaAitools = aitoolsModule ./aitools/nix/nixos.nix;
      darwinModules.cdaAitools = aitoolsModule ./aitools/nix/darwin.nix;

      formatter = forAllSystems (pkgs: pkgs.nixpkgs-fmt);
    };
}

{
  inputs = {
    nixpkgs.url = "github:nixos/nixpkgs/nixpkgs-unstable";
  };

  outputs = {
    self,
    nixpkgs,
  }: let
    supportedSystems = ["x86_64-linux" "aarch64-linux" "aarch64-darwin"];
    forAllSystems = nixpkgs.lib.genAttrs supportedSystems;
    nixpkgsFor = forAllSystems (system:
      import nixpkgs {
        inherit system;
        overlays = [
          self.overlays.default
        ];
      });
  in {
    overlays.default = final: prev: {
      reddont = final.rustPlatform.buildRustPackage {
        pname = "reddont";
        version = (final.lib.importTOML ./Cargo.toml).package.version;
        src = ./.;
        cargoLock.lockFile = ./Cargo.lock;
        nativeBuildInputs = [final.pkg-config];
        buildInputs = [final.aws-lc final.sqlite final.zstd];
        # The tests run on Bun, with packages from npm: see package.json.
        doCheck = false;
        # The program finds these beside its bin folder.
        postInstall = ''
          mkdir -p $out/share/reddont
          cp -R src/public src/assets src/vendor $out/share/reddont
        '';
        meta.mainProgram = "reddont";
      };
    };

    devShells = forAllSystems (system: let
      pkgs = nixpkgsFor."${system}";
    in
      {
        default = pkgs.mkShell {
          nativeBuildInputs = [
            pkgs.cargo
            pkgs.rustc
            pkgs.clippy
            pkgs.rustfmt
            pkgs.rust-analyzer
            pkgs.bun
            pkgs.biome
            pkgs.typescript-language-server
          ];
        };
      });

    packages = forAllSystems (system: let
      pkgs = nixpkgsFor."${system}";
    in {
      inherit (pkgs) reddont;
      default = pkgs.reddont;
    });

    apps = forAllSystems (system: let
      pkgs = nixpkgsFor.${system};
    in {
      default = {
        type = "app";
        program = "${pkgs.reddont}/bin/reddont";
        meta = {
          description = "Launch the Reddont app";
        };
      };
    });

    formatter = forAllSystems (system: nixpkgsFor."${system}".alejandra);

    nixosModules.default = {
      config,
      pkgs,
      lib,
      ...
    }:
      with lib; {
        options = {
          services.reddont = {
            enable = mkOption {
              type = types.bool;
              default = false;
              description = "Enable reddont";
            };
            port = mkOption {
              type = types.int;
              default = 3000;
              description = "Port to run reddont on";
            };
          };
        };

        config = mkIf config.services.reddont.enable {
          nixpkgs.overlays = [self.overlays.default];
          systemd.services.reddont = {
            description = "reddont service";
            wantedBy = ["multi-user.target"];

            serviceConfig = {
              ListenStream = "0.0.0.0:${toString config.services.reddont.port}";
              ExecStart = "${pkgs.reddont}/bin/reddont";
              Restart = "always";
            };

            # If the binary needs specific environment variables, set them here
            environment = {
              REDDONT_PORT = "${toString config.services.reddont.port}";
            };
          };
        };
      };
  };
}

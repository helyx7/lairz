{
  description = "Zoko57 — local-AI model manager TUI (Rust, ratatui)";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" ];
      forAll = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
      # 4-level version lives in VERSION (MAJOR.FEATURE.CHANGE.FIX)
      version = nixpkgs.lib.removeSuffix "\n" (builtins.readFile ./VERSION);
    in
    {
      packages = forAll (pkgs: rec {
        zoko57 = pkgs.rustPlatform.buildRustPackage {
          pname = "zoko57";
          inherit version;
          src = pkgs.lib.cleanSource ./.;
          cargoLock.lockFile = ./Cargo.lock;
          # runtime tools zoko shells out to (pgrep, systemctl --user, git for update check)
          nativeBuildInputs = [ pkgs.makeWrapper ];
          postInstall = ''
            wrapProgram $out/bin/zoko --suffix PATH : ${pkgs.lib.makeBinPath [ pkgs.procps pkgs.git ]}
          '';
          meta = {
            description = "Local-AI model manager TUI";
            mainProgram = "zoko";
            platforms = pkgs.lib.platforms.linux;
          };
        };
        default = zoko57;
      });

      apps = forAll (pkgs: rec {
        zoko = { type = "app"; program = "${self.packages.${pkgs.system}.default}/bin/zoko"; };
        default = zoko;
      });

      devShells = forAll (pkgs: {
        default = pkgs.mkShell {
          packages = with pkgs; [ cargo rustc rustfmt clippy rust-analyzer git ];
        };
      });
    };
}

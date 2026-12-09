{
  description = "LairZ — your own local-AI lair: TUI to manage and chat with local models (Rust, ratatui)";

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
        lairz = pkgs.rustPlatform.buildRustPackage {
          pname = "lairz";
          inherit version;
          src = pkgs.lib.cleanSource ./.;
          cargoLock.lockFile = ./Cargo.lock;
          # runtime tools lairz shells out to (pgrep, systemctl --user, git for update check)
          nativeBuildInputs = [ pkgs.makeWrapper ];
          nativeCheckInputs = [ pkgs.git ]; # skill-repo tests
          postInstall = ''
            wrapProgram $out/bin/lairz --suffix PATH : ${pkgs.lib.makeBinPath [ pkgs.procps pkgs.git ]}
          '';
          meta = {
            description = "Local-AI model manager TUI";
            mainProgram = "lairz";
            platforms = pkgs.lib.platforms.linux;
          };
        };
        default = lairz;
      });

      apps = forAll (pkgs: rec {
        lairz = { type = "app"; program = "${self.packages.${pkgs.system}.default}/bin/lairz"; };
        default = lairz;
      });

      devShells = forAll (pkgs: {
        default = pkgs.mkShell {
          packages = with pkgs; [ cargo rustc rustfmt clippy rust-analyzer git ];
        };
      });
    };
}

{
  description = "tog development environment";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  };

  outputs = { nixpkgs, ... }:
    let
      supportedSystems = [
        "x86_64-linux"
        "aarch64-darwin"
      ];
      forEachSupportedSystem = function:
        nixpkgs.lib.genAttrs supportedSystems (system:
          function (import nixpkgs { inherit system; }));
      developmentShellHook = ''
        export TOG_HOME="$PWD"
        export PATH="$PWD/target/release:$PATH"
      '';
      baseDevelopmentEnvironment = packageSet: packageSet.mkShell {
        packages = [
          packageSet.cargo
          packageSet.clippy
          packageSet.rust-analyzer
          packageSet.rustc
          packageSet.rustfmt
        ];

        inherit developmentShellHook;
      };
    in
    {
      devShells = forEachSupportedSystem (packageSet: {
        default = baseDevelopmentEnvironment packageSet;

        # Adds ngrok for `tog-remote --ngrok`. ngrok is unfree, so enter this
        # shell with `NIXPKGS_ALLOW_UNFREE=1 nix develop --impure .#remote`
        # and use it only when you need ngrok.
        remote = packageSet.mkShell {
          inputsFrom = [ (baseDevelopmentEnvironment packageSet) ];
          packages = [ packageSet.ngrok ];

          inherit developmentShellHook;
        };
      });
    };
}

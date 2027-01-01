{ pkgs, ... }:

{
  cachix.pull = [ "sagikazarmark-ci" ];

  packages = with pkgs; [
    just
    jq
    actionlint

    cargo-audit
    cargo-deny
    # Inspecting what the derive and schema macros generate.
    cargo-expand
    cargo-hack
    cargo-release
    cargo-semver-checks
    cargo-watch
  ];

  languages = {
    rust = {
      enable = true;
      channel = "stable";
      targets = [ "wasm32-unknown-unknown" ];

      lld.enable = true;
    };
  };
}

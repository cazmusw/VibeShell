# Native Proton launch engine (Linux)

This Nix derivation is a migration candidate, not an installed replacement for
the catalog service. Its low-level executable is for parity testing; do not make
it a file association. The public managed launcher must still classify the
target, obtain consent, validate the environment and approved maintenance
snapshot, and hold the appropriate catalog/environment locks. Wine prefixes do
not isolate the current user's data.

* `Tools::select` chooses **one** engine (Wineland, GE-Proton/UMU, Wine stable
  or staging); the caller passes the saved family. The automatic named
  LoliLand/Claude cases preserve the existing runner contract. An explicitly
  unavailable engine is an error, never a trigger to replay an installer.
* `Profile::parse` validates the compatibility JSON, argument and environment
  allowlists, optional working directory, desktop settings and renderer/display
  overrides. `Profile::arguments` preserves literal arguments and does not
  add saved options to a confirmed maintenance command.
* `Launch` carries a validated local target, an existing private prefix,
  private lock directory, catalog UUID or legacy canonical-path SHA-256,
  working directory, argv, selected profile and runner. `launch_locked`
  serializes start/stop, runs the target in its stable user scope with
  `--no-new-privs`, and propagates the actual exit status. Managed callers set
  `wait_for_descendants`: the application lock stays held after the bootstrapper
  returns while the user manager reports the scope active.
* Raw mode accepts the five legacy runtime paths, `--wine`, `--claude-installer`,
  `--restart`, and a literal `-- FILE`; it intentionally rejects managed database
  operations. The runtime package contains no Python and does not use a shell
  to expand filenames/arguments. Test fixtures use a shell only as an inert
  substitute for the runner and user manager.

Build the standalone derivation with the project's pinned package set:
`pkgs.callPackage ./modules/compatibility/proton-launch-rs {}`.
`cargo test --locked` exercises the native ELF with an interpreter-free PATH,
lock interoperation, exact operands, error propagation, and simulated manager
states. These fixtures **do not** verify an actual Wine desktop, systemd user
session or Windows installation, nor do they count towards the 60 EXE corpus.
The packaged managed entry points remain unchanged pending full catalog,
migration, confirmation and end-to-end parity. No system activation is required.

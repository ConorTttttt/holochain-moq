# holochain-moq-conductor

A helper program that runs Holochain without an admin port. The application starts it and sends its admin
requests over a private channel (`crates/conductor-channel`), so no other program has anything to connect to.

The applications start it when they get `--holochain-config <conductor-config.yaml>`, and ask for the passphrase. They
look for it next to their own program file, so build both:

```bash
cargo build -p holochain-moq-conductor -p holochain-moq-app-web
target/debug/holochain-moq-app-web --holochain-config <conductor-config.yaml>
```

- **Data:** `--config` names an existing `conductor-config.yaml`, for example from `hc sandbox generate
  --in-process-lair`. The admin ports in it are ignored. The keystore must run in-process.
- **Requests:** only the ones `crates/hdk-bridge` makes (`is_allowed` in `src/main.rs`). Installing apps and updating
  DNAs still needs Holochain's own tools.
- **Credentials:** at start the helper cancels every credential left on the apps named with `--app-id`.
- **Lifetime:** it exits when the channel closes, also when the application crashes. It ignores a terminal's Ctrl-C, so
  that the application can finish its cleanup first.
- **One at a time:** a second helper on the same data does not start.

## What it does not stop

Administrators, and malware that replaces our programs or records the passphrase as it is typed. On Linux other programs
of the same user cannot read the helper's memory or open its channel. Windows has no such protection for ordinary programs.

## Licence

This crate's code has the workspace's licence, but the program contains Holochain's `holochain` crate, which is CAL-1.0.
Whoever receives the program must be able to get its source code. Keep `holochain` out of the other shipped crates.

## Tests

```bash
cargo test --locked -p holochain-moq-conductor-channel -p holochain-moq-conductor -- --test-threads=1
```

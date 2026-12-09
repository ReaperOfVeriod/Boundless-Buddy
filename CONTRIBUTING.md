# Contributing

Thanks for helping improve Boundless Buddy. It is a small, game-specific tracker, so changes should keep its memory findings, emulator behavior, and OBS interface easy to verify.

## Set up

You need Rust/Cargo. For in-game checks, use melonDS 1.1 with the ARM9 GDB stub on port `3333`, JIT disabled, and Break on startup disabled. Load your own copy of Boundless Black 2 and a save; ROMs and saves are not included.

Run the app from the repository root:

```sh
cargo run
```

The OBS Browser Source is `http://127.0.0.1:8787`. Use `cargo run -- --no-ui` for plain logs.

## Making a change

- Keep emulator memory access read-only and keep the service bound to localhost.
- Preserve the GDB handshake, no-ack negotiation, bounded memory reads, and reconnect behavior unless the change specifically targets them.
- For memory-reader changes, state which ROM code, emulator version, and in-game state support the finding. Update [technical notes](docs/TECHNICAL.md) and mark validation accurately in the [checklist](docs/TEST_PLAN.md).
- For API or overlay changes, document changes to `/api/state` and preserve escaping, the OBS source URL, HP fallback behavior, and reduced-motion support where applicable.
- Keep UI and code changes focused; avoid adding dependencies without a clear need.
- Never commit ROMs, saves, savestates, raw RAM dumps, personal filesystem paths, or private ROM hashes.

## Before handing off a change

Run these checks when applicable:

```sh
cargo check
git diff --check
```

Describe what changed and what was verified. Distinguish a live emulator observation from an assumption or an untested code path. Do not start or restart a running emulator for validation without the maintainer's direction; manual gameplay checks are normally performed by the maintainer.

For bug reports, include the OS, melonDS version, game state, expected behavior, observed behavior, and relevant tracker output. Remove personal file paths, ROM hashes, and save data before sharing logs publicly.

# Repository guidance for coding agents

## Project

Boundless Buddy is a local Rust service and OBS browser overlay for Pokémon Boundless Black 2. Read [README.md](README.md), [technical notes](docs/TECHNICAL.md), and the [validation checklist](docs/TEST_PLAN.md) before changing emulator or memory-reading behavior.

## Preserve these constraints

- Keep the emulator adapter read-only. Never add writes, cheats, save edits, or ROM modification.
- Bind the HTTP service to `127.0.0.1`; do not expose the overlay API on the LAN.
- Treat memory offsets as verified only for the documented ROM code (`IMWE01`) and melonDS 1.1 unless new evidence confirms broader support. Document the emulator version and observed game state for new findings.
- Keep GDB reads bounded to melonDS 1.1's packet limit, retain the accepted connection while game/save memory initializes, and preserve the prompt handshake/continue behavior.
- Keep the five-second memory polling interval unless a measured change justifies a different cadence. Memory reads can affect gameplay pacing.
- Avoid new dependencies for small tasks. Preserve the existing JSON fields, localhost OBS URL, sprite fallback, HP colors, and reduced-motion behavior unless the task calls for changing them.
- Do not add ROMs, save files, savestates, raw RAM dumps, personal paths, or private ROM hashes to the repository.

## Change workflow

- Check the working tree before editing and avoid overwriting unrelated changes.
- Keep code changes focused. Update `docs/TECHNICAL.md` when memory layouts, protocol flow, API behavior, or implementation details change. Update `docs/TEST_PLAN.md` when validation status changes; keep assumptions separate from confirmed findings.
- Update `README.md` for user-facing setup or behavior changes. Update `CONTRIBUTING.md` if the development workflow changes.
- Run `cargo check` after Rust changes and `git diff --check` before handing work back. Do not add or run tests unless the user asks.
- Do not start, stop, or restart the user's emulator or ROM to validate changes unless explicitly asked. Manual in-game validation is usually performed by the maintainer.
- Do not commit or push unless the user asks.

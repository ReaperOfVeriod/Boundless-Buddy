# Boundless Buddy

A small, local OBS overlay for **Pokémon Boundless Black 2**. It reads your party from melonDS and displays Pokémon sprites, names, and HP.

You need Rust/Cargo and melonDS 1.1.

## Quick start

1. In melonDS, enable the ARM9 GDB stub on port `3333`. Keep **JIT** and **Break on startup** disabled, then load your game and save.
2. From this folder, run:

   ```sh
   cargo run
   ```

3. In OBS, add a **Browser Source** with this address:

   ```text
   http://127.0.0.1:8787
   ```

The tracker connects automatically and shows a terminal dashboard. Use `cargo run -- --no-ui` for plain logs instead. The service listens on your computer only.

## What to expect

- Party data refreshes every five seconds. HP updates live during battle; outside battle, the overlay shows save data.
- The tracker reads emulator memory and never writes to the game. It does not need your ROM or save file.
- Pokémon names work offline. Sprites load from the [Boundless Black 2 Pokédex](https://magickappy.github.io/boundless-black-2/docs/#dex), so they need an internet connection.
- melonDS 1.1 may need to be restarted after a GDB connection is interrupted.
- Memory reads are serviced by the emulator, so occasional gameplay hitching may still occur.

## Troubleshooting

- **No party data:** Check that Boundless Black 2 is loaded, the save is open, and the ARM9 GDB stub is enabled on port `3333`.
- **The tracker cannot connect:** Keep melonDS open and try again. If it previously lost a GDB connection, restart melonDS.
- **Sprites are missing:** Check your internet connection.

## Documentation

- [Technical notes](docs/TECHNICAL.md): memory layouts, GDB flow, decoding, API, and known limits.
- [Validation checklist](docs/TEST_PLAN.md): confirmed behavior and follow-up checks.
- [Contributing](CONTRIBUTING.md): development setup and change guidelines.

# Boundless Buddy

A small local Rust service and OBS browser overlay for Pokémon Boundless Black 2. It reads party data from melonDS 1.1 over the ARM9 GDB stub in read-only mode and displays pixel sprites, names, and live HP in a compact overlay.

## Run

Install Rust, then run `cargo run` from this folder and add `http://127.0.0.1:8787/` as an OBS Browser Source. The service binds to localhost only.

## Send sample state

```sh
curl -X PUT http://127.0.0.1:8787/api/state \\
  -H 'content-type: application/json' \\
  -d '{"game":"Pokémon Boundless Black 2","source":"manual","party":[{"species_id":25,"nickname":"Pikachu","hp":31,"max_hp":31}],"note":"Manual sample"}'
```

The overlay shows each party Pokémon's pixel sprite, name, current/max HP, and a proportional HP bar. HP colors shift from green to yellow below half health and red at 15% or lower. Idle sprites gently bob; reduced-motion settings disable the animation.

Names and sprite filenames come from the official [Boundless Black 2 Pokédex documentation](https://magickappy.github.io/boundless-black-2/docs/#dex). The local index contains all 1,317 species/form entries. Sprite PNGs are loaded from the documentation site, so names remain available offline but artwork needs an internet connection.

## Automatic melonDS tracking

Enable melonDS's GDB stub, keep JIT off, and load Boundless Black 2. Start this service and it will connect to `127.0.0.1:3333`. It checks the ROM game code (`IMWE01`) before reading the party. The reader resumes emulation immediately and sends memory-read commands only; it never writes to the game.

The SaveControl pointer chain and Gen 5 party record decoder were validated live against Oshawott #501 at Lv. 5, 20/20 HP, with Tackle and Tail Whip; its record checksum matched. Later snapshots decoded Patrat #504 and Zigzagoon #263. The reader keeps one GDB connection open, enables GDB no-ack mode when supported, caches the save-image pointer, and polls the party every five seconds in memory-read batches. This avoids waiting for a separate acknowledgement after each read response and combines adjacent pointer reads. It checks for game code `IMWE01`, resumes emulation after connecting, and never writes to the game. melonDS still services each memory request synchronously, so this reduces read overhead but cannot guarantee zero gameplay jitter.

You can start the tracker before melonDS. It waits for the ARM9 GDB port, keeps the accepted connection open while the game code and save pointers become ready, then polls party memory every five seconds. Temporary invalid or not-yet-ready memory responses are retried on that same connection. After a socket failure, it retries with a backoff capped at 15 seconds. melonDS 1.1 has a GDB stub cleanup issue after a real client disconnect, so a broken session can still require restarting the emulator; see the [upstream detach fix](https://github.com/melonDS-emu/melonDS/pull/2792).

The browser checks local state every two seconds but rebuilds the overlay only when party data changes. No ROM or save files are bundled or required.

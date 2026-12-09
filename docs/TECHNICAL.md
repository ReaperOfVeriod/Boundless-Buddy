# Technical notes

Boundless Buddy is a local Rust service for **Pokémon Boundless Black 2**. It reads emulator memory from melonDS over the ARM9 GDB stub, converts the party into JSON, and serves an OBS browser overlay. Memory access is read-only.

## Runtime flow

1. The tracker connects to `127.0.0.1:3333` and identifies the ROM by reading six bytes at `0x023FFE0C`. The expected game code is `IMWE01`.
2. It sends the GDB continue command so the game can run, then keeps the same connection while waiting for game and save memory to become readable.
3. It follows the save pointer chain, reads and decodes the party, and probes the battle objects for live HP.
4. It publishes the latest snapshot at `http://127.0.0.1:8787/api/state`. The browser source checks that endpoint every two seconds; game memory is polled every five seconds.

The GDB handshake enables no-ack mode when melonDS advertises `QStartNoAckMode`. This avoids waiting for an acknowledgement after every reply. Adjacent battle pointers are read in one request where possible. melonDS still services each memory request synchronously, so occasional gameplay hitching remains possible.

## Verified save layout

These addresses and record fields were validated live with melonDS 1.1 and the user's Boundless Black 2 ROM (`IMWE01`). Pointers must fall inside the DS main RAM range `0x02000000–0x023FFFFF` before they are followed.

### Save pointer chain

| Address | Meaning |
| --- | --- |
| `0x0209A338` | Pointer to SaveControl |
| `SaveControl + 0x10` | Pointer to save-control data |
| `save-control data + 0x34` | Pointer to save image |
| `save image + 0x18E04` | Party count and padding |
| `save image + 0x18E08` | First party record |

The save-image pointer is cached for the connected session. A party record is 220 bytes (PK5). The count is capped at six. Reads are batched in chunks no larger than 444 bytes for the initial count plus two records, then up to 440 bytes for each remaining pair; this stays within melonDS 1.1's GDB memory-read limit.

### PK5 decoding

Each record is decrypted using its checksum and personality value, then its four 32-byte data blocks are restored to the order indicated by the personality value. The checksum is checked before fields are used.

| Decrypted record offset | Field |
| --- | --- |
| `0x08` | Species ID (`u16`) |
| `0x40`, bits 3–7 | Form |
| `0x8C` | Level |
| `0x8E` | Current HP (`u16`) |
| `0x90` | Maximum HP (`u16`) |

Records with a bad checksum, an empty species ID, an invalid level, zero maximum HP, or current HP above maximum are skipped. Species/form names and sprite paths come from [`web/pokedex.json`](../web/pokedex.json), based on the [Boundless Black 2 Pokédex](https://magickappy.github.io/boundless-black-2/docs/#dex). If a form entry is missing, the base-form entry is used; otherwise the overlay falls back to `Species <id>`. The browser loads sprite PNGs from the documentation site.

## Verified battle HP layout

The live probe follows this Black 2 object chain:

| Location | Meaning |
| --- | --- |
| `0x021410F4` | Pointer to GameSystem |
| `GameSystem + 0x08` | Pointer to proc system |
| `proc system + 0x08` | Pointer to current proc |
| `current proc + 0x04` | Current overlay ID (`u32`) |
| `current proc + 0x14` | Pointer to battle module work |
| `battle module + 0xCC` | Client 0 battle-party pointers and count |

Overlay ID `167` indicates that a battle is active. The overlay ID and battle-module pointer are read together. The battle-party block is `0x1C` bytes: up to six pointers followed by a `u32` count at offset `0x18`.

Each valid battle-party pointer refers to a `0x1A`-byte structure:

| Structure offset | Field |
| --- | --- |
| `0x0C` | Species ID (`u16`) |
| `0x0E` | Maximum HP (`u16`) |
| `0x10` | Current HP (`u16`) |
| `0x18` | Level |
| `0x19` | Save-party index |

Live data is applied only when species, level, and HP checks pass against the decoded save party. A failed or inactive battle probe leaves save-backed HP in place. The live layout was observed matching all three party slots during a battle.

## Overlay and command line

- `GET /api/state` returns the current snapshot.
- `PUT /api/state` replaces it for manual integrations; the next automatic poll replaces it with emulator data. The tracker preserves its internal event field.
- A snapshot contains `game`, `source`, `party`, `note`, and `event`. Each party slot contains `species_id`, `nickname`, `hp`, `max_hp`, and optional `level` and `sprite_url`.
- The service binds to localhost on port `8787`; the OBS Browser Source uses `http://127.0.0.1:8787`.
- In a terminal, `cargo run` shows the dashboard. Use `cargo run -- --no-ui` for plain logs. `--help` and `--version` print command information.
- The overlay shows pixel sprites, names, current/max HP, and a proportional bar. HP color is green above half, yellow below half, and red at 15% or less. Sprites bob gently; reduced-motion preferences disable animation.

## Connection and recovery

The tracker retries a refused or lost connection with a delay that grows from two seconds to a 15-second cap. If the ROM or save pointers are not ready yet, it retries reads on the existing GDB connection every two seconds. Invalid live-battle data falls back to save-backed HP without dropping the connection.

melonDS 1.1 has a GDB stub cleanup issue after a real client disconnect. A stale session can prevent reconnection until melonDS is restarted; see the [upstream detach fix](https://github.com/melonDS-emu/melonDS/pull/2792).

## Validation and limits

- Live checks confirmed the ROM code, save pointer chain, PK5 checksum/decoder, names and sprites for Oshawott (#501), Patrat (#504), and Galarian Zigzagoon (#263), and a 3/3 live battle-party match.
- One-second polling felt laggy. Five-second polling with no-ack mode felt smoother to the user, but this was not a controlled benchmark.
- The tracker currently displays party identity and HP only. It does not expose moves, stats, or status conditions in the overlay.
- Party reorder/capture handling, long-session stability, and repeated emulator-restart recovery still need more validation.
- Memory offsets are verified for the observed Boundless Black 2 ROM in melonDS 1.1; other hack revisions or emulator versions may use different layouts.

See the [validation checklist](TEST_PLAN.md) for follow-up checks.

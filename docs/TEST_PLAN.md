# Validation checklist

## Confirmed

- [x] melonDS 1.1 identifies the loaded ROM as Boundless Black 2 (`IMWE01`).
- [x] The save pointer chain and PK5 checksum/decoder produce the expected party data.
- [x] Oshawott (#501), Patrat (#504), and Galarian Zigzagoon (#263) display with the expected names and sprites.
- [x] During battle, live HP matched all three party slots and appeared in the overlay.
- [x] Five-second polling with GDB no-ack mode felt smoother than the earlier one-second profile in user testing. This was a qualitative check, not a controlled benchmark.

## Follow-up

- [ ] Check HP changes from damage and healing, then verify save-backed HP outside battle.
- [ ] Reorder the party, capture a Pokémon, and confirm the overlay follows the new party.
- [ ] Run a longer session and check for stale HP, disconnects, or growing resource use.
- [ ] Restart melonDS and verify reconnection behavior; note that melonDS 1.1 may require a full emulator restart after a GDB disconnect.
- [ ] For performance comparisons, use the same gameplay segment and record tracker/emulator CPU, resident memory, polling interval, and observed hitching.

Keep ROM files, save files, and raw memory dumps out of the repository. Record the emulator version and game state when reporting a validation result.

See [technical notes](TECHNICAL.md) for the verified memory layouts and implementation details.

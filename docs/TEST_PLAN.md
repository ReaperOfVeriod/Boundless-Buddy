# Reproducible validation plan

1. Record emulator name/version, OS package/source, hack release, base game region/revision, and ROM hash locally (never publish ROM data).
2. Start a clean save; record party species, nickname, level, HP, status, and moves from the summary screen.
3. Capture emulator RAM or use a supported debugger read-only interface at idle, in menus, in battle, and after party reorder/capture/heal. Preserve raw dumps with state descriptions.
4. Identify candidate structures from known retail BW2 sources, but label each address as a hypothesis. Confirm species, level, HP, moves, and party count over multiple transitions and cold reloads.
5. Only accept a profile if all fields match at least two independent states and invalid/wrong-game inputs are rejected. Compare original game vs hack under same emulator and region where possible.
6. Add fixtures using synthetic byte arrays, then parser tests for bounds, endian, empty slots, eggs, malformed data, and unknown species/move IDs.
7. Run the app with no emulator, emulator closed, unsupported build, and supported profile; ensure overlay remains responsive and never writes to emulator memory.
8. Start the tracker before melonDS; verify refused connections back off, then attach once the emulator exposes port 3333. Test attachment during ROM startup so temporary invalid game/save pointers do not close the accepted GDB socket.
9. After a stable session, simulate a client disconnect and confirm whether the emulator accepts a new GDB client without a restart. Repeat with a melonDS build containing the upstream GDB detach/EOF cleanup fix.

## Current status

Live validation was performed in melonDS 1.1 with Boundless Black 2 game code `IMWE01`:

- The SaveControl pointer chain reached a save image whose party count was 1 at the initial snapshot.
- After the user's save advanced, the live reader decoded Oshawott (#501), level 5, 20/20 HP, moves 33 and 39; the encrypted record checksum matched.
- Later live snapshots decoded Patrat (#504) at level 2, 14/14 HP and Zigzagoon (#263) at level 2, 13/13 HP.
- The Rust service and browser overlay showed all three species with official pixel sprites.
- One-second polling felt laggy to the user. The optimized reader caches the save-image pointer, batches party reads, and polls every five seconds. The user reported gameplay felt smooth with this profile; a longer play-session soak test remains outstanding.

Still to verify: long-session stability, party reorder/capture updates, damage/healing changes, alternative-form mapping, and recovery after repeated emulator restarts. Base species and all documented forms have name/sprite entries; moves are parsed internally but not shown in the compact overlay. Memory writes are not part of this adapter.

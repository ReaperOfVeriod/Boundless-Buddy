use axum::{extract::State, routing::{get, put}, Json, Router};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, io::{IsTerminal, Read, Write}, net::TcpStream, sync::{Arc, OnceLock, RwLock}, thread, time::Duration};
use tower_http::{cors::CorsLayer, services::ServeDir};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Slot {
    species_id: Option<u16>,
    nickname: String,
    hp: Option<u16>,
    max_hp: Option<u16>,
    #[serde(default)]
    level: Option<u8>,
    #[serde(default)]
    sprite_url: Option<String>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Snapshot { game: String, source: String, party: Vec<Slot>, note: String, #[serde(default)] event: String }
type Shared = Arc<RwLock<Snapshot>>;
async fn get_state(State(s): State<Shared>) -> Json<Snapshot> { Json(s.read().unwrap().clone()) }
async fn update(State(s): State<Shared>, Json(v): Json<Snapshot>) -> Json<Snapshot> {
    let mut current = s.write().unwrap();
    let mut updated = v;
    updated.event = current.event.clone();
    *current = updated.clone();
    Json(updated)
}

const PARTY_COUNT_ADDR: u32 = 0x0209_A338;
const SAVE_PARTY_COUNT: u32 = 0x18E04;
const SAVE_PARTY: u32 = 0x18E08;
const PK5_PARTY_SIZE: usize = 220;
const PARTY_POLL_INTERVAL: Duration = Duration::from_secs(5);
const RETRY_INITIAL: Duration = Duration::from_secs(2);
const RETRY_MAX: Duration = Duration::from_secs(15);
// Black 2's live battle objects: GameSystem -> proc system -> battle proc ->
// main module -> client 0's BTL_POKEPARAM pointers. These addresses are also
// used by the Boundless-aware Gen 5 reader.
const GAME_SYSTEM_PTR: u32 = 0x0214_10F4;
const BATTLE_OVERLAY_ID: u32 = 167;
const PROC_SYSTEM_OFFSET: u32 = 0x08;
const CURRENT_PROC_OFFSET: u32 = 0x08;
const PROC_OVERLAY_OFFSET: u32 = 0x04;
const PROC_WORK_OFFSET: u32 = 0x14;
const BATTLE_PARTIES_OFFSET: u32 = 0xCC;
const BATTLE_PARTY_STRIDE: usize = 0x1C;
const BATTLE_MON_READ_SIZE: usize = 0x1A;
const BATTLE_MON_SPECIES_OFFSET: usize = 0x0C;
const BATTLE_MON_MAX_HP_OFFSET: usize = 0x0E;
const BATTLE_MON_HP_OFFSET: usize = 0x10;
const BATTLE_MON_LEVEL_OFFSET: usize = 0x18;
const BATTLE_MON_PARTY_INDEX_OFFSET: usize = 0x19;
const BLOCK_POSITIONS: [u8; 128] = [
    0,1,2,3, 0,1,3,2, 0,2,1,3, 0,3,1,2,
    0,2,3,1, 0,3,2,1, 1,0,2,3, 1,0,3,2,
    2,0,1,3, 3,0,1,2, 2,0,3,1, 3,0,2,1,
    1,2,0,3, 1,3,0,2, 2,1,0,3, 3,1,0,2,
    2,3,0,1, 3,2,0,1, 1,2,3,0, 1,3,2,0,
    2,1,3,0, 3,1,2,0, 2,3,1,0, 3,2,1,0,
    0,1,2,3, 0,1,3,2, 0,2,1,3, 0,3,1,2,
    0,2,3,1, 0,3,2,1, 1,0,2,3, 1,0,3,2,
];

fn read_packet(stream: &mut TcpStream, acknowledge: bool) -> std::io::Result<Vec<u8>> {
    let mut byte = [0u8; 1];
    loop {
        stream.read_exact(&mut byte)?;
        match byte[0] {
            b'+' => continue,
            b'$' => break,
            _ => continue,
        }
    }
    let mut data = Vec::new();
    loop {
        stream.read_exact(&mut byte)?;
        if byte[0] == b'#' { break; }
        data.push(byte[0]);
    }
    let mut checksum = [0u8; 2];
    stream.read_exact(&mut checksum)?;
    if acknowledge { stream.write_all(b"+")?; }
    Ok(data)
}

fn send_packet(stream: &mut TcpStream, payload: &[u8]) -> std::io::Result<()> {
    let sum = payload.iter().fold(0u8, |a, b| a.wrapping_add(*b));
    const HEX: &[u8; 16] = b"0123456789abcdef";
    stream.write_all(b"$")?;
    stream.write_all(payload)?;
    stream.write_all(&[b'#', HEX[(sum >> 4) as usize], HEX[(sum & 0x0F) as usize]])?;
    stream.flush()
}

fn read_mem(stream: &mut TcpStream, address: u32, length: usize, no_ack_mode: bool) -> std::io::Result<Vec<u8>> {
    send_packet(stream, format!("m{address:x},{length:x}").as_bytes())?;
    let response = read_packet(stream, !no_ack_mode)?;
    if response.starts_with(b"E") || response.len() != length * 2 {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, format!(
            "memory read at 0x{address:08x} for {length} bytes failed (response: {})",
            String::from_utf8_lossy(&response)
        )));
    }
    let mut bytes = Vec::with_capacity(length);
    for pair in response.chunks_exact(2) {
        let high = hex_nibble(pair[0]).ok_or(std::io::ErrorKind::InvalidData)?;
        let low = hex_nibble(pair[1]).ok_or(std::io::ErrorKind::InvalidData)?;
        bytes.push((high << 4) | low);
    }
    Ok(bytes)
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b { b'0'..=b'9' => Some(b - b'0'), b'a'..=b'f' => Some(b - b'a' + 10), b'A'..=b'F' => Some(b - b'A' + 10), _ => None }
}

fn read_u32(stream: &mut TcpStream, address: u32, no_ack_mode: bool) -> std::io::Result<u32> {
    let b = read_mem(stream, address, 4, no_ack_mode)?;
    Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn valid_ram_pointer(p: u32) -> bool { (0x0200_0000..0x0240_0000).contains(&p) }

fn set_status(shared: &Shared, source: &str, note: String) {
    let mut current = shared.write().unwrap();
    current.source = source.into();
    current.note = note;
}

fn report_event(shared: &Shared, terminal_ui: bool, message: impl Into<String>) {
    let message = message.into();
    if terminal_ui {
        shared.write().unwrap().event = message;
    } else {
        eprintln!("{message}");
    }
}

fn terminal_row(out: &mut impl Write, text: &str) {
    let mut line = String::new();
    for word in text.split_whitespace() {
        let separator = usize::from(!line.is_empty());
        if line.chars().count() + separator + word.chars().count() > 59 && !line.is_empty() {
            let _ = writeln!(out, "│ {:<59}│", line);
            line.clear();
        }
        if !line.is_empty() { line.push(' '); }
        if word.chars().count() > 59 {
            for chunk in word.chars().collect::<Vec<_>>().chunks(59) {
                if !line.is_empty() {
                    let _ = writeln!(out, "│ {:<59}│", line);
                    line.clear();
                }
                line.extend(chunk);
                if line.chars().count() == 59 {
                    let _ = writeln!(out, "│ {:<59}│", line);
                    line.clear();
                }
            }
        } else {
            line.push_str(word);
        }
    }
    if !line.is_empty() || text.is_empty() {
        let _ = writeln!(out, "│ {:<59}│", line);
    }
}

fn render_terminal(shared: &Shared, overlay_url: &str) {
    let snapshot = shared.read().unwrap().clone();
    let mut out = std::io::stdout().lock();
    let _ = write!(out, "\x1b[2J\x1b[H");
    let _ = writeln!(out, "\x1b[1;36m╭─ Boundless Buddy ──────────────────────────────────────────╮\x1b[0m");
    terminal_row(&mut out, &snapshot.game);
    terminal_row(&mut out, &format!("OBS overlay  {overlay_url}"));
    let status_color = if snapshot.source.contains("read-only") { "32" }
        else if snapshot.source.contains("disconnected") { "31" }
        else { "33" };
    let source: String = snapshot.source.chars().take(46).collect();
    let _ = write!(out, "│ melonDS      \x1b[{status_color}m{:<46}\x1b[0m│\n", source);
    let _ = writeln!(out, "├────────────────────────────────────────────────────────────┤");
    let _ = writeln!(out, "│ PARTY                                                      │");
    if snapshot.party.is_empty() {
        terminal_row(&mut out, "Waiting for party data…");
    } else {
        for mon in snapshot.party.iter().take(6) {
            let (current, max) = match (mon.hp, mon.max_hp) {
                (Some(hp), Some(max_hp)) if max_hp > 0 => (hp, max_hp),
                _ => (0, 0),
            };
            let pct = if max > 0 { (current as usize * 100 / max as usize).min(100) } else { 0 };
            let filled = pct * 12 / 100;
            let bar = format!("{}{}", "━".repeat(filled), "╌".repeat(12 - filled));
            let color = if max == 0 { "90" } else if pct <= 15 { "31" } else if pct < 50 { "33" } else { "32" };
            let hp = if max > 0 { format!("{current}/{max}") } else { "--/--".into() };
            let name = if mon.nickname.chars().count() > 20 {
                format!("{}…", mon.nickname.chars().take(19).collect::<String>())
            } else { mon.nickname.clone() };
            let _ = writeln!(out, "│ {:<20} {:>7}  \x1b[{color}m{bar}\x1b[0m                 │", name, hp);
        }
    }
    let _ = writeln!(out, "├────────────────────────────────────────────────────────────┤");
    let status = if snapshot.source.contains("disconnected") {
        "Status: Reconnecting to melonDS"
    } else if snapshot.source.contains("not supported") {
        "Status: ROM not recognized"
    } else if snapshot.source.contains("initializing") {
        "Status: Connected · waiting for game memory"
    } else if snapshot.source.contains("waiting for save") {
        "Status: Connected · waiting for save data"
    } else if snapshot.note.contains("battle not active") {
        "Status: Outside battle · showing save HP"
    } else if snapshot.note.contains("Live HP verified") {
        "Status: Battle active · live HP"
    } else if snapshot.note.contains("Live HP read failed") || snapshot.note.contains("Showing save-backed HP") {
        "Status: Live HP unavailable · showing save HP"
    } else if snapshot.source.contains("Waiting for melonDS") {
        "Status: Waiting for melonDS"
    } else if snapshot.party.is_empty() {
        "Status: Waiting for party data"
    } else {
        "Status: Party loaded · live HP updates in battle"
    };
    terminal_row(&mut out, status);
    terminal_row(&mut out, "Refresh: every 5s  ·  Ctrl+C to stop");
    let _ = writeln!(out, "╰────────────────────────────────────────────────────────────╯");
    let _ = out.flush();
}

fn next_retry_delay(current: Duration) -> Duration {
    std::cmp::min(current.saturating_mul(2), RETRY_MAX)
}

fn crypt(data: &mut [u8], mut seed: u32) {
    for chunk in data.chunks_exact_mut(2) {
        seed = seed.wrapping_mul(0x41C6_4E6D).wrapping_add(0x6073);
        let word = u16::from_le_bytes([chunk[0], chunk[1]]) ^ (seed >> 16) as u16;
        chunk.copy_from_slice(&word.to_le_bytes());
    }
}

fn decrypt_pk5(record: &mut [u8]) -> bool {
    if record.len() != PK5_PARTY_SIZE { return false; }
    let pid = u32::from_le_bytes(record[0..4].try_into().unwrap());
    let checksum = u16::from_le_bytes(record[6..8].try_into().unwrap());
    let sv = ((pid >> 13) & 31) as usize;
    crypt(&mut record[8..136], checksum as u32);
    crypt(&mut record[136..], pid);

    let mut slot_of = [0usize, 1, 2, 3];
    let mut perm = [0usize, 1, 2, 3];
    for i in 0..3 {
        let desired = BLOCK_POSITIONS[sv * 4 + i] as usize;
        let j = slot_of[desired];
        if j != i {
            for k in 0..32 { record.swap(8 + i * 32 + k, 8 + j * 32 + k); }
            let block_at_i = perm[i];
            perm[j] = block_at_i;
            slot_of[block_at_i] = j;
        }
    }
    let sum = record[8..136].chunks_exact(2).fold(0u16, |acc, c| {
        acc.wrapping_add(u16::from_le_bytes([c[0], c[1]]))
    });
    sum == checksum
}

#[derive(Clone, Deserialize)]
struct DexEntry { name: String, sprite: String }

fn dex_entry(id: u16, form: u8) -> Option<DexEntry> {
    static DEX: OnceLock<HashMap<(u16, u8), DexEntry>> = OnceLock::new();
    DEX.get_or_init(|| {
        let rows: HashMap<String, DexEntry> = serde_json::from_str(include_str!("../web/pokedex.json")).unwrap_or_default();
        rows.into_iter().filter_map(|(key, entry)| {
            let (id, form) = key.split_once('-')?;
            Some(((id.parse::<u16>().ok()?, form.parse::<u8>().ok()?), entry))
        }).collect()
    }).get(&(id, form)).or_else(|| DEX.get().and_then(|d| d.get(&(id, 0)))).cloned()
}

fn find_save_image(stream: &mut TcpStream, no_ack_mode: bool) -> std::io::Result<u32> {
    let save_control = read_u32(stream, PARTY_COUNT_ADDR, no_ack_mode)
        .map_err(|e| std::io::Error::new(e.kind(), format!("SaveControl pointer read: {e}")))?;
    if !valid_ram_pointer(save_control) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData,
            format!("SaveControl pointer 0x{save_control:08x} is outside RAM")));
    }
    let save_control_data = read_u32(stream, save_control + 0x10, no_ack_mode)
        .map_err(|e| std::io::Error::new(e.kind(), format!("save data pointer read: {e}")))?;
    if !valid_ram_pointer(save_control_data) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData,
            format!("save data pointer 0x{save_control_data:08x} is outside RAM")));
    }
    let save = read_u32(stream, save_control_data + 0x34, no_ack_mode)
        .map_err(|e| std::io::Error::new(e.kind(), format!("save image pointer read: {e}")))?;
    if !valid_ram_pointer(save) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData,
            format!("save image pointer 0x{save:08x} is outside RAM")));
    }
    Ok(save)
}

fn read_party(stream: &mut TcpStream, save: u32, no_ack_mode: bool) -> std::io::Result<Vec<Slot>> {
    // Include the count/padding plus the first two records in one <=575-byte request.
    let prefix = read_mem(stream, save + SAVE_PARTY_COUNT, 4 + PK5_PARTY_SIZE * 2, no_ack_mode)?;
    let count = prefix[0].min(6);
    let total = count as usize * PK5_PARTY_SIZE;
    let mut records = Vec::with_capacity(total);
    let first_records = (count as usize).min(2) * PK5_PARTY_SIZE;
    records.extend_from_slice(&prefix[4..4 + first_records]);
    let mut offset = first_records;
    while offset < total {
        // melonDS 1.1's GDB stub accepts at most 575 bytes per memory read.
        // Two party records (440 bytes) fit comfortably under that limit.
        let length = (total - offset).min(PK5_PARTY_SIZE * 2);
        records.extend(read_mem(stream, save + SAVE_PARTY + offset as u32, length, no_ack_mode)?);
        offset += length;
    }
    let mut party = Vec::new();
    for mut record in records.chunks_exact(PK5_PARTY_SIZE).map(|c| c.to_vec()) {
        if !decrypt_pk5(&mut record) { continue; }
        let species = u16::from_le_bytes([record[8], record[9]]);
        let level = record[0x8C];
        let hp = u16::from_le_bytes([record[0x8E], record[0x8F]]);
        let max_hp = u16::from_le_bytes([record[0x90], record[0x91]]);
        if species == 0 || level == 0 || level > 100 || max_hp == 0 || hp > max_hp { continue; }
        let form = record[0x40] >> 3;
        let entry = dex_entry(species, form);
        let nickname = entry.as_ref().map(|e| e.name.clone()).unwrap_or_else(|| format!("Species {species}"));
        let sprite_url = entry.map(|e| format!("https://magickappy.github.io/boundless-black-2/docs/{}", e.sprite));
        party.push(Slot { species_id: Some(species), nickname, hp: Some(hp), max_hp: Some(max_hp), level: Some(level), sprite_url });
    }
    Ok(party)
}

struct LiveHpProbe {
    matched: usize,
    diagnostic: String,
}

fn overlay_live_hp(stream: &mut TcpStream, party: &mut [Slot], no_ack_mode: bool) -> std::io::Result<LiveHpProbe> {
    let mut updates = Vec::new();
    let mut mismatches = Vec::new();
    let game_system = read_u32(stream, GAME_SYSTEM_PTR, no_ack_mode)?;
    if !valid_ram_pointer(game_system) {
        return Ok(LiveHpProbe { matched: 0, diagnostic: format!("GameSystem pointer 0x{game_system:08x} is invalid") });
    }
    let proc_system = read_u32(stream, game_system + PROC_SYSTEM_OFFSET, no_ack_mode)?;
    if !valid_ram_pointer(proc_system) {
        return Ok(LiveHpProbe { matched: 0, diagnostic: format!("proc-system pointer 0x{proc_system:08x} is invalid") });
    }
    let battle_proc = read_u32(stream, proc_system + CURRENT_PROC_OFFSET, no_ack_mode)?;
    if !valid_ram_pointer(battle_proc) {
        return Ok(LiveHpProbe { matched: 0, diagnostic: format!("current-proc pointer 0x{battle_proc:08x} is invalid") });
    }
    // The overlay ID and battle-module pointer are inside one small contiguous
    // block. Read them together to save a GDB round trip on every poll.
    let proc_data = read_mem(stream, battle_proc + PROC_OVERLAY_OFFSET, 0x14, no_ack_mode)?;
    let overlay = u32::from_le_bytes(proc_data[0..4].try_into().unwrap());
    if overlay != BATTLE_OVERLAY_ID {
        return Ok(LiveHpProbe { matched: 0, diagnostic: format!("battle not active (current overlay {overlay}, expected {BATTLE_OVERLAY_ID})") });
    }
    let main_offset = (PROC_WORK_OFFSET - PROC_OVERLAY_OFFSET) as usize;
    let main = u32::from_le_bytes(proc_data[main_offset..main_offset + 4].try_into().unwrap());
    if !valid_ram_pointer(main) {
        return Ok(LiveHpProbe { matched: 0, diagnostic: format!("battle-module pointer 0x{main:08x} is invalid") });
    }
    let party_data = read_mem(stream, main + BATTLE_PARTIES_OFFSET, BATTLE_PARTY_STRIDE, no_ack_mode)?;
    let count = u32::from_le_bytes(party_data[0x18..0x1C].try_into().unwrap()).min(6) as usize;
    for battle_slot in 0..count {
        let start = battle_slot * 4;
        let mon = u32::from_le_bytes(party_data[start..start + 4].try_into().unwrap());
        if !valid_ram_pointer(mon) { continue; }
        let data = read_mem(stream, mon, BATTLE_MON_READ_SIZE, no_ack_mode)?;
        let species = u16::from_le_bytes([data[BATTLE_MON_SPECIES_OFFSET], data[BATTLE_MON_SPECIES_OFFSET + 1]]);
        let max_hp = u16::from_le_bytes([data[BATTLE_MON_MAX_HP_OFFSET], data[BATTLE_MON_MAX_HP_OFFSET + 1]]);
        let hp = u16::from_le_bytes([data[BATTLE_MON_HP_OFFSET], data[BATTLE_MON_HP_OFFSET + 1]]);
        let level = data[BATTLE_MON_LEVEL_OFFSET];
        let party_index = data[BATTLE_MON_PARTY_INDEX_OFFSET] as usize;
        let Some(slot) = party.get(party_index) else {
            mismatches.push(format!("battle mon {battle_slot}: party index {party_index} is out of range"));
            continue;
        };
        if Some(species) != slot.species_id || level == 0 || level > 100
            || slot.level.is_some_and(|saved_level| level < saved_level)
            || max_hp == 0 || hp > max_hp
        {
            mismatches.push(format!(
                "battle mon {battle_slot} -> party {}: live species={species}, Lv.{level}, HP={hp}/{max_hp}; save species={:?}, Lv.{:?}",
                party_index + 1, slot.species_id, slot.level
            ));
            continue;
        }
        updates.push((party_index, hp, max_hp));
    }
    for (index, hp, max_hp) in &updates {
        party[*index].hp = Some(*hp);
        party[*index].max_hp = Some(*max_hp);
    }
    let diagnostic = if mismatches.is_empty() {
        format!("matched {}/{} live battle-party slots", updates.len(), count)
    } else {
        format!("matched {}/{}; {}", updates.len(), count, mismatches.join(" | "))
    };
    Ok(LiveHpProbe { matched: updates.len(), diagnostic })
}

fn melon_ds_loop(shared: Shared, terminal_ui: bool) {
    let mut retry_delay = RETRY_INITIAL;
    let mut last_connect_error = String::new();
    loop {
        match TcpStream::connect("127.0.0.1:3333") {
            Ok(socket) => {
                report_event(&shared, terminal_ui, "Connected to melonDS ARM9 GDB");
                last_connect_error.clear();
                // melonDS 1.1 may take longer to answer the first GDB packet
                // after a client attaches. A short timeout drops the session
                // during qSupported and leaves another stale server socket.
                let _ = socket.set_read_timeout(Some(Duration::from_secs(10)));
                let _ = socket.set_write_timeout(Some(Duration::from_secs(2)));
                let mut stream = socket;
                let mut handshake_accepted = false;
                let mut last_live_diagnostic = String::new();
                let result = (|| -> std::io::Result<()> {
                    // melonDS 1.1 requires this initial ack promptly; attaching halts until 'c'.
                    stream.write_all(b"+")?;
                    send_packet(&mut stream, b"qSupported:")?;
                    report_event(&shared, terminal_ui, "Sent GDB handshake");
                    let supported = read_packet(&mut stream, true).map_err(|e| {
                        std::io::Error::new(e.kind(), format!("GDB qSupported reply: {e}"))
                    })?;
                    let supports_no_ack = supported.windows(b"QStartNoAckMode+".len())
                        .any(|feature| feature == b"QStartNoAckMode+");
                    let no_ack_mode = if supports_no_ack {
                        send_packet(&mut stream, b"QStartNoAckMode")?;
                        read_packet(&mut stream, true)? == b"OK"
                    } else {
                        false
                    };
                    report_event(&shared, terminal_ui, if no_ack_mode {
                        "GDB connected; no-ack mode enabled, emulation continuing"
                    } else {
                        "GDB connected; using standard acknowledgements, emulation continuing"
                    });
                    handshake_accepted = true;
                    retry_delay = RETRY_INITIAL;
                    send_packet(&mut stream, b"c")?;
                    // melonDS 1.1 can buffer an immediately coalesced second packet after `c`.
                    thread::sleep(Duration::from_millis(100));

                    // Keep the accepted GDB session alive while the ROM initializes.
                    // Closing it on a transient game-code or pointer miss can wedge
                    // melonDS 1.1's stub, which does not clean up every EOF path.
                    loop {
                        match read_mem(&mut stream, 0x023F_FE0C, 6, no_ack_mode) {
                            Ok(game_code) if game_code == b"IMWE01" => break,
                            Ok(game_code) => {
                                let found = String::from_utf8_lossy(&game_code);
                                set_status(&shared, "melonDS game not supported", format!(
                                    "Expected Boundless Black 2 (IMWE01); found {found}. Waiting on the same connection."
                                ));
                            }
                            Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
                                set_status(&shared, "melonDS initializing", format!(
                                    "GDB is connected; waiting for readable game memory. {e}"
                                ));
                            }
                            Err(e) => return Err(std::io::Error::new(e.kind(), format!("game-code read: {e}"))),
                        }
                        thread::sleep(Duration::from_secs(2));
                    }

                    let save_image = loop {
                        match find_save_image(&mut stream, no_ack_mode) {
                            Ok(save) => break save,
                            Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
                                set_status(&shared, "melonDS waiting for save", format!(
                                    "GDB is connected; waiting for the save pointers to become valid. {e}"
                                ));
                                thread::sleep(Duration::from_secs(2));
                            }
                            Err(e) => return Err(e),
                        }
                    };

                    loop {
                        match read_party(&mut stream, save_image, no_ack_mode) {
                            Ok(mut party) => {
                                let live_diagnostic = match overlay_live_hp(&mut stream, &mut party, no_ack_mode) {
                                    Ok(probe) => {
                                        // Keep diagnostics quiet unless the observed
                                        // candidate layout result changes.
                                        if probe.diagnostic != last_live_diagnostic {
                                            if !terminal_ui {
                                                report_event(&shared, terminal_ui, format!("Live HP probe: {}", probe.diagnostic));
                                            }
                                            last_live_diagnostic = probe.diagnostic.clone();
                                        }
                                        if !party.is_empty() && probe.matched == party.len() {
                                            "Live HP verified against the current party.".to_string()
                                        } else {
                                            format!("Live HP probe: {}. Showing save-backed HP.", probe.diagnostic)
                                        }
                                    }
                                    // The complete RSP error packet was consumed, so
                                    // retain save-backed HP and keep this connection.
                                    Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
                                        format!("Live HP read failed; showing save-backed HP: {e}")
                                    }
                                    Err(e) => return Err(std::io::Error::new(e.kind(), format!("live HP read: {e}"))),
                                };
                                let mut current = shared.write().unwrap();
                                current.source = if no_ack_mode {
                                    "melonDS 1.1 · read-only · no-ack".into()
                                } else {
                                    "melonDS 1.1 · read-only".into()
                                };
                                current.party = party;
                                current.note = format!("Live party from verified Boundless Black 2 Gen 5 save layout. {live_diagnostic}");
                                drop(current);
                                thread::sleep(PARTY_POLL_INTERVAL);
                            }
                            Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
                                set_status(&shared, "melonDS waiting for save", format!(
                                    "GDB is still connected; retrying the party read. {e}"
                                ));
                                thread::sleep(Duration::from_secs(2));
                            }
                            Err(e) => return Err(std::io::Error::new(e.kind(), format!("party read: {e}"))),
                        }
                    }
                })();
                drop(stream); // after 'c', disconnect leaves emulation running
                if let Err(ref e) = result {
                    report_event(&shared, terminal_ui, format!("melonDS GDB session ended: {e}"));
                    set_status(&shared, "manual (melonDS disconnected)", format!(
                        "Waiting for melonDS ARM9 GDB on 127.0.0.1:3333. {e}"
                    ));
                    retry_delay = if handshake_accepted { RETRY_INITIAL } else { retry_delay };
                    retry_delay = next_retry_delay(retry_delay);
                }
            }
            Err(e) => {
                let message = e.to_string();
                if message != last_connect_error {
                    report_event(&shared, terminal_ui, format!("Cannot connect to melonDS ARM9 GDB: {e}"));
                    last_connect_error = message;
                }
                set_status(&shared, "manual (melonDS disconnected)", format!(
                    "Waiting for melonDS ARM9 GDB on 127.0.0.1:3333. {e}"
                ));
                retry_delay = next_retry_delay(retry_delay);
            }
        }
        thread::sleep(retry_delay);
    }
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("Boundless Buddy — Pokémon Boundless Black 2 OBS tracker\n\nUSAGE:\n    boundless-tracker [--no-ui]\n\nStarts the local overlay at http://127.0.0.1:8787 and connects to melonDS ARM9 GDB on port 3333.\nThe terminal dashboard is enabled automatically when run interactively. Use --no-ui for plain logs.");
        return;
    }
    if args.iter().any(|arg| arg == "--version" || arg == "-V") {
        println!("boundless-tracker {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    let terminal_ui = !args.iter().any(|arg| arg == "--no-ui") && std::io::stdout().is_terminal();
    let state: Shared = Arc::new(RwLock::new(Snapshot { game:"Pokémon Boundless Black 2".into(), source:"Waiting for melonDS".into(), party:vec![], note:"Enable the ARM9 GDB stub in melonDS; the tracker will connect automatically.".into(), event:String::new() }));
    let tracker_state = state.clone();
    thread::spawn(move || melon_ds_loop(tracker_state, terminal_ui));
    let overlay_url = "http://127.0.0.1:8787";
    if terminal_ui {
        let ui_state = state.clone();
        thread::spawn(move || loop {
            render_terminal(&ui_state, overlay_url);
            thread::sleep(Duration::from_secs(1));
        });
    }
    let app = Router::new().route("/api/state", get(get_state)).route("/api/state", put(update))
        .nest_service("/", ServeDir::new("web"))
        .layer(CorsLayer::permissive()).with_state(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:8787").await.unwrap();
    if !terminal_ui { println!("Overlay: {overlay_url}"); }
    axum::serve(listener, app).await.unwrap();
}

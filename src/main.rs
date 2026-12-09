use axum::{extract::State, routing::{get, put}, Json, Router};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, io::{Read, Write}, net::TcpStream, sync::{Arc, OnceLock, RwLock}, thread, time::Duration};
use tower_http::{cors::CorsLayer, services::ServeDir};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Slot {
    species_id: Option<u16>,
    nickname: String,
    hp: Option<u16>,
    max_hp: Option<u16>,
    #[serde(default)]
    sprite_url: Option<String>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Snapshot { game: String, source: String, party: Vec<Slot>, note: String }
type Shared = Arc<RwLock<Snapshot>>;
async fn get_state(State(s): State<Shared>) -> Json<Snapshot> { Json(s.read().unwrap().clone()) }
async fn update(State(s): State<Shared>, Json(v): Json<Snapshot>) -> Json<Snapshot> {
    *s.write().unwrap() = v.clone(); Json(v)
}

const PARTY_COUNT_ADDR: u32 = 0x0209_A338;
const SAVE_PARTY_COUNT: u32 = 0x18E04;
const SAVE_PARTY: u32 = 0x18E08;
const PK5_PARTY_SIZE: usize = 220;
const PARTY_POLL_INTERVAL: Duration = Duration::from_secs(5);
const RETRY_INITIAL: Duration = Duration::from_secs(2);
const RETRY_MAX: Duration = Duration::from_secs(15);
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

fn read_packet(stream: &mut TcpStream) -> std::io::Result<Vec<u8>> {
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
    stream.write_all(b"+")?;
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

fn read_mem(stream: &mut TcpStream, address: u32, length: usize) -> std::io::Result<Vec<u8>> {
    send_packet(stream, format!("m{address:x},{length:x}").as_bytes())?;
    let response = read_packet(stream)?;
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

fn read_u32(stream: &mut TcpStream, address: u32) -> std::io::Result<u32> {
    let b = read_mem(stream, address, 4)?;
    Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn valid_ram_pointer(p: u32) -> bool { (0x0200_0000..0x0240_0000).contains(&p) }

fn set_status(shared: &Shared, source: &str, note: String) {
    let mut current = shared.write().unwrap();
    current.source = source.into();
    current.note = note;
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

fn find_save_image(stream: &mut TcpStream) -> std::io::Result<u32> {
    let save_control = read_u32(stream, PARTY_COUNT_ADDR)
        .map_err(|e| std::io::Error::new(e.kind(), format!("SaveControl pointer read: {e}")))?;
    if !valid_ram_pointer(save_control) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData,
            format!("SaveControl pointer 0x{save_control:08x} is outside RAM")));
    }
    let save_control_data = read_u32(stream, save_control + 0x10)
        .map_err(|e| std::io::Error::new(e.kind(), format!("save data pointer read: {e}")))?;
    if !valid_ram_pointer(save_control_data) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData,
            format!("save data pointer 0x{save_control_data:08x} is outside RAM")));
    }
    let save = read_u32(stream, save_control_data + 0x34)
        .map_err(|e| std::io::Error::new(e.kind(), format!("save image pointer read: {e}")))?;
    if !valid_ram_pointer(save) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData,
            format!("save image pointer 0x{save:08x} is outside RAM")));
    }
    Ok(save)
}

fn read_party(stream: &mut TcpStream, save: u32) -> std::io::Result<Vec<Slot>> {
    // Include the count/padding plus the first two records in one <=575-byte request.
    let prefix = read_mem(stream, save + SAVE_PARTY_COUNT, 4 + PK5_PARTY_SIZE * 2)?;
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
        records.extend(read_mem(stream, save + SAVE_PARTY + offset as u32, length)?);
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
        party.push(Slot { species_id: Some(species), nickname, hp: Some(hp), max_hp: Some(max_hp), sprite_url });
    }
    Ok(party)
}

fn melon_ds_loop(shared: Shared) {
    let mut retry_delay = RETRY_INITIAL;
    let mut last_connect_error = String::new();
    loop {
        match TcpStream::connect("127.0.0.1:3333") {
            Ok(socket) => {
                eprintln!("Connected to melonDS ARM9 GDB");
                last_connect_error.clear();
                let _ = socket.set_read_timeout(Some(Duration::from_secs(2)));
                let _ = socket.set_write_timeout(Some(Duration::from_secs(2)));
                let mut stream = socket;
                let mut handshake_accepted = false;
                let result = (|| -> std::io::Result<()> {
                    // melonDS 1.1 requires this initial ack promptly; attaching halts until 'c'.
                    stream.write_all(b"+")?;
                    send_packet(&mut stream, b"qSupported:")?;
                    eprintln!("Sent GDB handshake");
                    let _ = read_packet(&mut stream)?;
                    eprintln!("GDB handshake accepted; continuing emulation");
                    handshake_accepted = true;
                    retry_delay = RETRY_INITIAL;
                    send_packet(&mut stream, b"c")?;
                    // melonDS 1.1 can buffer an immediately coalesced second packet after `c`.
                    thread::sleep(Duration::from_millis(100));

                    // Keep the accepted GDB session alive while the ROM initializes.
                    // Closing it on a transient game-code or pointer miss can wedge
                    // melonDS 1.1's stub, which does not clean up every EOF path.
                    loop {
                        match read_mem(&mut stream, 0x023F_FE0C, 6) {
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
                        match find_save_image(&mut stream) {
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
                        match read_party(&mut stream, save_image) {
                            Ok(party) => {
                                let mut current = shared.write().unwrap();
                                current.source = "melonDS 1.1 · read-only".into();
                                current.party = party;
                                current.note = "Live party from verified Boundless Black 2 Gen 5 save layout.".into();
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
                    eprintln!("melonDS GDB session ended: {e}");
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
                    eprintln!("Cannot connect to melonDS ARM9 GDB: {e}");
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
    let state: Shared = Arc::new(RwLock::new(Snapshot { game:"Pokémon Boundless Black 2".into(), source:"manual".into(), party:vec![], note:"Automatic memory reading is not configured or verified.".into() }));
    let tracker_state = state.clone();
    thread::spawn(move || melon_ds_loop(tracker_state));
    let app = Router::new().route("/api/state", get(get_state)).route("/api/state", put(update))
        .nest_service("/", ServeDir::new("web"))
        .layer(CorsLayer::permissive()).with_state(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:8787").await.unwrap();
    println!("Overlay: http://127.0.0.1:8787");
    axum::serve(listener, app).await.unwrap();
}

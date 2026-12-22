//! Official Agar.io v23 native protocol used by the Rust worker.
//! The rolling outgoing cipher and incoming static XOR key are ported from the
//! validated Node probe; no JavaScript runtime is involved.

pub const PROTOCOL_VERSION: u32 = 23;
pub const EKS: u32 = 0x0000_7999;
/// Hard cap on the decompressed size of one 0xFF envelope. A legitimate
/// UPDATE_NODES frame is far below this; the cap exists so a corrupt or
/// hostile length header cannot force a huge allocation before validation.
pub const MAX_LZ4_OUTPUT: usize = 4 * 1024 * 1024;
/// Maximum nickname size in bytes accepted by `pkt_spawn_checked`.
pub const MAX_NICK_BYTES: usize = 128;
/// Maximum ping echo size accepted by `pkt_pong_checked` and `decode_inner`.
pub const MAX_PONG_ECHO_BYTES: usize = 4096;
const MURMUR_C: u32 = 0x5BD1_E995;
const MURMUR_SEED: u32 = 114_296_087;

pub fn mix_key(mut key: u32) -> u32 {
    key = key.wrapping_mul(MURMUR_C);
    key = (key >> 24) ^ key;
    key = key.wrapping_mul(MURMUR_C);
    key ^= MURMUR_SEED;
    key = (key >> 13) ^ key;
    key = key.wrapping_mul(MURMUR_C);
    (key >> 15) ^ key
}

pub fn derive_rolling_key(host_plus_path: &str, version: &str) -> u32 {
    let data = format!("{host_plus_path}{version}").into_bytes();
    let mut h = (data.len() as u32) ^ 0xff;
    let mut i = 0usize;
    while i + 4 <= data.len() {
        let mut k = u32::from_le_bytes(data[i..i + 4].try_into().unwrap());
        k = k.wrapping_mul(MURMUR_C);
        k = (k >> 24) ^ k;
        k = k.wrapping_mul(MURMUR_C);
        h = h.wrapping_mul(MURMUR_C) ^ k;
        i += 4;
    }
    let remaining = data.len() - i;
    if remaining >= 3 {
        h ^= (data[i + 2] as u32) << 16;
    }
    if remaining >= 2 {
        h ^= (data[i + 1] as u32) << 8;
    }
    if remaining >= 1 {
        h = (h ^ data[i] as u32).wrapping_mul(MURMUR_C);
    }
    h = (h >> 13) ^ h;
    h = h.wrapping_mul(MURMUR_C);
    (h >> 15) ^ h
}

#[derive(Default)]
pub struct OutCipher {
    key: Option<u32>,
}
impl OutCipher {
    pub fn initialize(&mut self, key: u32) {
        self.key = Some(key);
    }
    pub fn encrypt(&mut self, plain: &[u8]) -> Result<Vec<u8>, String> {
        let key = self.key.ok_or("outgoing cipher not initialized")?;
        if plain.is_empty() {
            // An empty packet must not advance the rolling key, otherwise a
            // no-op send desynchronises the cipher from the server.
            return Ok(Vec::new());
        }
        let kb = key.to_le_bytes();
        let out: Vec<u8> = plain
            .iter()
            .enumerate()
            .map(|(i, b)| b ^ kb[i & 3])
            .collect();
        self.key = Some(mix_key(key));
        Ok(out)
    }
}

pub fn xor_frame(raw: &[u8], key: u32) -> Vec<u8> {
    let kb = key.to_le_bytes();
    raw.iter().enumerate().map(|(i, b)| b ^ kb[i & 3]).collect()
}

pub fn pkt_establish(version: u32) -> Vec<u8> {
    let mut b = vec![0xfe];
    b.extend_from_slice(&version.to_le_bytes());
    b
}
pub fn pkt_client_key(key: i64) -> Vec<u8> {
    let mut b = vec![0xff];
    b.extend_from_slice(&key.to_le_bytes());
    b
}
/// Checked spawn packet: rejects nicknames containing NUL or longer than
/// `MAX_NICK_BYTES` instead of silently producing a malformed packet.
pub fn pkt_spawn_checked(nick: &str) -> Result<Vec<u8>, String> {
    if nick.contains('\0') {
        return Err("nickname contains NUL".into());
    }
    if nick.len() > MAX_NICK_BYTES {
        return Err(format!(
            "nickname is {} bytes, limit is {MAX_NICK_BYTES}",
            nick.len()
        ));
    }
    let mut b = vec![0x00];
    b.extend_from_slice(nick.as_bytes());
    b.push(0);
    Ok(b)
}

/// Legacy spawn packet kept for call-site compatibility. It sanitises the
/// nickname (cut at the first NUL, truncate to `MAX_NICK_BYTES` on a char
/// boundary) rather than failing. Prefer `pkt_spawn_checked` for new code.
pub fn pkt_spawn(nick: &str) -> Vec<u8> {
    let nick = nick.split('\0').next().unwrap_or("");
    let mut end = nick.len().min(MAX_NICK_BYTES);
    while end > 0 && !nick.is_char_boundary(end) {
        end -= 1;
    }
    pkt_spawn_checked(&nick[..end]).unwrap_or_else(|_| vec![0x00, 0x00])
}
pub fn pkt_mouse(x: i32, y: i32, integrity: u32) -> Vec<u8> {
    let mut b = vec![0x10];
    b.extend_from_slice(&x.to_le_bytes());
    b.extend_from_slice(&y.to_le_bytes());
    b.extend_from_slice(&integrity.to_le_bytes());
    b
}
/// Checked pong packet: rejects an echo longer than `MAX_PONG_ECHO_BYTES`.
pub fn pkt_pong_checked(echo: &[u8]) -> Result<Vec<u8>, String> {
    if echo.len() > MAX_PONG_ECHO_BYTES {
        return Err(format!(
            "pong echo is {} bytes, limit is {MAX_PONG_ECHO_BYTES}",
            echo.len()
        ));
    }
    let mut b = vec![0xe3];
    b.extend_from_slice(echo);
    Ok(b)
}

/// Legacy pong packet kept for call-site compatibility. It truncates an
/// over-long echo to `MAX_PONG_ECHO_BYTES`. Prefer `pkt_pong_checked`.
pub fn pkt_pong(echo: &[u8]) -> Vec<u8> {
    pkt_pong_checked(&echo[..echo.len().min(MAX_PONG_ECHO_BYTES)]).unwrap_or_else(|_| vec![0xe3])
}

/// Raw LZ4 block decompression used by the decrypted 0xFF envelope.
pub fn decompress_block(input: &[u8], expected: usize) -> Result<Vec<u8>, String> {
    if expected > MAX_LZ4_OUTPUT {
        return Err(format!(
            "LZ4: expected output {expected} exceeds limit {MAX_LZ4_OUTPUT}"
        ));
    }
    let mut out = Vec::with_capacity(expected);
    let mut ip = 0usize;
    while ip < input.len() {
        let token = input[ip];
        ip += 1;
        let mut lit = (token >> 4) as usize;
        if lit == 15 {
            loop {
                if ip >= input.len() {
                    return Err("LZ4: truncated literal length".into());
                }
                let more = input[ip] as usize;
                ip += 1;
                lit = lit
                    .checked_add(more)
                    .ok_or("LZ4: literal length overflow")?;
                if more != 255 {
                    break;
                }
            }
        }
        if lit > input.len() - ip || lit > expected - out.len() {
            return Err("LZ4: literal overrun".into());
        }
        out.extend_from_slice(&input[ip..ip + lit]);
        ip += lit;
        if ip >= input.len() {
            break;
        }
        if ip + 1 >= input.len() {
            return Err("LZ4: truncated match offset".into());
        }
        let offset = input[ip] as usize | ((input[ip + 1] as usize) << 8);
        ip += 2;
        if offset == 0 || offset > out.len() {
            return Err("LZ4: match offset out of range".into());
        }
        let mut ml = (token & 0x0f) as usize;
        if ml == 15 {
            loop {
                if ip >= input.len() {
                    return Err("LZ4: truncated match length".into());
                }
                let more = input[ip] as usize;
                ip += 1;
                ml = ml.checked_add(more).ok_or("LZ4: match length overflow")?;
                if more != 255 {
                    break;
                }
            }
        }
        ml += 4;
        if ml > expected - out.len() {
            return Err("LZ4: match overruns output".into());
        }
        let mut mp = out.len() - offset;
        for _ in 0..ml {
            let b = out[mp];
            out.push(b);
            mp += 1;
        }
    }
    if out.len() != expected {
        return Err(format!("LZ4: got {} expected {expected}", out.len()));
    }
    Ok(out)
}

#[derive(Clone, Debug)]
pub struct WireCell {
    pub id: u32,
    pub x: f64,
    pub y: f64,
    pub size: f64,
    pub is_virus: bool,
    pub is_agitated: bool,
    pub is_ejected: bool,
    pub is_food: bool,
    pub r: u8,
    pub g: u8,
    pub b: u8,
    /// Packed 0xRRGGBB. White when the record omits the COLOR_PRESENT flag.
    pub color: u32,
    /// Raw v23 flag bytes from the UPDATE_NODES cell record.
    pub flags: u8,
    pub extended_flags: u8,
    /// Presence bits for the optional fields. `color` defaults to white even
    /// when `has_color` is false; an explicit white or black is still present.
    pub has_color: bool,
    pub has_name: bool,
    pub has_skin: bool,
    pub skin: String,
    pub name: String,
    pub player_id: Option<u32>,
}
impl Default for WireCell {
    fn default() -> Self {
        Self {
            id: 0,
            x: 0.0,
            y: 0.0,
            size: 0.0,
            is_virus: false,
            is_agitated: false,
            is_ejected: false,
            is_food: false,
            r: 0,
            g: 0,
            b: 0,
            color: 0x00ff_ffff,
            flags: 0,
            extended_flags: 0,
            has_color: false,
            has_name: false,
            has_skin: false,
            skin: String::new(),
            name: String::new(),
            player_id: None,
        }
    }
}
#[derive(Clone, Debug)]
pub enum Decoded {
    Update {
        eaten: Vec<(u32, u32)>,
        cells: Vec<WireCell>,
        removed: Vec<u32>,
    },
    Position {
        x: f64,
        y: f64,
        scale: f64,
    },
    ClearAll,
    ClearOwned,
    AddOwnedCell(u32),
    Border {
        min_x: f64,
        min_y: f64,
        max_x: f64,
        max_y: f64,
        game_mode: Option<u32>,
        server_name: String,
    },
    Ping(Vec<u8>),
    CaptchaRequest,
    Outdated,
    Unknown(u8),
}

struct Reader<'a> {
    b: &'a [u8],
    p: usize,
}
impl<'a> Reader<'a> {
    fn new(b: &'a [u8]) -> Self {
        Self { b, p: 0 }
    }
    fn remaining(&self) -> usize {
        self.b.len().saturating_sub(self.p)
    }
    fn need(&self, n: usize) -> Result<(), String> {
        if self.p + n > self.b.len() {
            Err(format!(
                "reader: need {n} at {}, have {}",
                self.p,
                self.remaining()
            ))
        } else {
            Ok(())
        }
    }
    fn u8(&mut self) -> Result<u8, String> {
        self.need(1)?;
        let v = self.b[self.p];
        self.p += 1;
        Ok(v)
    }
    fn u16(&mut self) -> Result<u16, String> {
        self.need(2)?;
        let v = u16::from_le_bytes(self.b[self.p..self.p + 2].try_into().unwrap());
        self.p += 2;
        Ok(v)
    }
    fn u32(&mut self) -> Result<u32, String> {
        self.need(4)?;
        let v = u32::from_le_bytes(self.b[self.p..self.p + 4].try_into().unwrap());
        self.p += 4;
        Ok(v)
    }
    fn i32(&mut self) -> Result<i32, String> {
        self.need(4)?;
        let v = i32::from_le_bytes(self.b[self.p..self.p + 4].try_into().unwrap());
        self.p += 4;
        Ok(v)
    }
    fn f32(&mut self) -> Result<f32, String> {
        self.need(4)?;
        let v = f32::from_le_bytes(self.b[self.p..self.p + 4].try_into().unwrap());
        self.p += 4;
        Ok(v)
    }
    fn f64(&mut self) -> Result<f64, String> {
        self.need(8)?;
        let v = f64::from_le_bytes(self.b[self.p..self.p + 8].try_into().unwrap());
        self.p += 8;
        Ok(v)
    }
    fn string(&mut self) -> Result<String, String> {
        let start = self.p;
        while self.p < self.b.len() && self.b[self.p] != 0 {
            self.p += 1;
        }
        if self.p >= self.b.len() {
            return Err(format!(
                "reader: unterminated string at {start}, no NUL before end of packet"
            ));
        }
        let s = String::from_utf8_lossy(&self.b[start..self.p]).to_string();
        self.p += 1; // consume the NUL terminator
        Ok(s)
    }
    /// Reject trailing bytes so a malformed packet is never partially read
    /// as a different, apparently valid message.
    fn finish(&self) -> Result<(), String> {
        if self.remaining() == 0 {
            Ok(())
        } else {
            Err(format!(
                "reader: {} trailing bytes at {}",
                self.remaining(),
                self.p
            ))
        }
    }
}

pub fn decode_inner(bytes: &[u8], version: u32) -> Result<Decoded, String> {
    let mut r = Reader::new(bytes);
    if r.remaining() == 0 {
        return Err("empty inner".into());
    }
    let opcode = r.u8()?;
    match opcode {
        0x10 => {
            let eat_count = r.u16()? as usize;
            if eat_count > r.remaining() / 8 {
                return Err(format!(
                    "update: eaten count {eat_count} exceeds {} remaining bytes",
                    r.remaining()
                ));
            }
            let mut eaten = Vec::with_capacity(eat_count);
            for _ in 0..eat_count {
                let hunter = r.u32()?;
                let prey = r.u32()?;
                eaten.push((hunter, prey));
            }
            let mut cells = Vec::new();
            loop {
                // The cell list must end with an explicit zero id. Running
                // out of bytes first is a truncated packet, not a short list.
                let id = r.u32()?;
                if id == 0 {
                    break;
                }
                let x = r.i32()? as f64;
                let y = r.i32()? as f64;
                let size = r.u16()? as f64;
                let flags = r.u8()?;
                let mut c = WireCell {
                    id,
                    x,
                    y,
                    size,
                    flags,
                    is_virus: flags & 0x01 != 0,
                    is_agitated: flags & 0x10 != 0,
                    is_ejected: flags & 0x20 != 0,
                    is_food: flags & 0x80 != 0,
                    has_color: flags & 0x02 != 0,
                    has_skin: flags & 0x04 != 0,
                    has_name: flags & 0x08 != 0,
                    ..Default::default()
                };
                if version >= 11 && c.is_food {
                    c.extended_flags = r.u8()?;
                }
                if c.has_color {
                    c.r = r.u8()?;
                    c.g = r.u8()?;
                    c.b = r.u8()?;
                    c.color = ((c.r as u32) << 16) | ((c.g as u32) << 8) | c.b as u32;
                }
                if c.has_skin {
                    c.skin = r.string()?;
                }
                if c.has_name {
                    c.name = r.string()?;
                }
                if version >= 19 && c.extended_flags & 0x04 != 0 {
                    c.player_id = Some(r.u32()?);
                }
                cells.push(c);
            }
            let mut removed = Vec::new();
            if r.remaining() > 0 {
                let n = if version < 6 {
                    r.u32()?
                } else {
                    r.u16()? as u32
                } as usize;
                if r.remaining() != n * 4 {
                    return Err(format!(
                        "update: removed count {n} needs {} bytes, have {}",
                        n * 4,
                        r.remaining()
                    ));
                }
                removed.reserve(n);
                for _ in 0..n {
                    removed.push(r.u32()?);
                }
            }
            r.finish()?;
            Ok(Decoded::Update {
                eaten,
                cells,
                removed,
            })
        }
        0x11 => {
            let x = r.f32()? as f64;
            let y = r.f32()? as f64;
            let scale = r.f32()? as f64;
            r.finish()?;
            Ok(Decoded::Position { x, y, scale })
        }
        0x12 => {
            r.finish()?;
            Ok(Decoded::ClearAll)
        }
        0x14 => {
            r.finish()?;
            Ok(Decoded::ClearOwned)
        }
        0x20 => {
            let id = r.u32()?;
            r.finish()?;
            Ok(Decoded::AddOwnedCell(id))
        }
        0x40 => {
            let min_x = r.f64()?;
            let min_y = r.f64()?;
            let max_x = r.f64()?;
            let max_y = r.f64()?;
            let mut game_mode = None;
            let mut server_name = String::new();
            if r.remaining() > 0 {
                if r.remaining() < 4 {
                    return Err(format!(
                        "border: truncated game_mode, {} bytes remain",
                        r.remaining()
                    ));
                }
                game_mode = Some(r.u32()?);
                if r.remaining() > 0 {
                    server_name = r.string()?;
                }
            }
            r.finish()?;
            Ok(Decoded::Border {
                min_x,
                min_y,
                max_x,
                max_y,
                game_mode,
                server_name,
            })
        }
        0x55 => {
            r.finish()?;
            Ok(Decoded::CaptchaRequest)
        }
        0x80 => {
            r.finish()?;
            Ok(Decoded::Outdated)
        }
        0xe2 => {
            let echo = &bytes[1..];
            if echo.len() > MAX_PONG_ECHO_BYTES {
                return Err(format!(
                    "ping: echo is {} bytes, limit is {MAX_PONG_ECHO_BYTES}",
                    echo.len()
                ));
            }
            Ok(Decoded::Ping(echo.to_vec()))
        }
        // Unknown opcodes have no known layout to validate against. They are
        // reported as-is and never reinterpreted as a known message.
        other => Ok(Decoded::Unknown(other)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn outbound_packets_match_node_bytes() {
        assert_eq!(pkt_establish(23), hex("fe17000000"));
        assert_eq!(pkt_client_key(EKS as i64), hex("ff9979000000000000"));
        assert_eq!(pkt_spawn("Probe"), b"\0Probe\0".to_vec());
        assert_eq!(pkt_spawn(""), b"\0\0");
        assert_eq!(pkt_mouse(-305, -1234, 0x11223344).len(), 13);
    }
    #[test]
    fn v23_update_decodes_eaten_colors_presence_flags_and_removed() {
        let mut p = vec![0x10];
        p.extend_from_slice(&2u16.to_le_bytes());
        p.extend_from_slice(&7u32.to_le_bytes());
        p.extend_from_slice(&8u32.to_le_bytes());
        p.extend_from_slice(&9u32.to_le_bytes());
        p.extend_from_slice(&10u32.to_le_bytes());

        // Every single-byte flag set. With FOOD set on v23, the extra flags
        // byte follows before the optional colour, skin and name.
        p.extend_from_slice(&101u32.to_le_bytes());
        p.extend_from_slice(&(-321i32).to_le_bytes());
        p.extend_from_slice(&654i32.to_le_bytes());
        p.extend_from_slice(&77u16.to_le_bytes());
        p.push(0xbf);
        p.push(0x00);
        p.extend_from_slice(&[0x12, 0x34, 0xab]);
        p.extend_from_slice(b"ghost\0hunter\0");

        // Explicit white is present. FOOD's extended byte requests PLAYER_ID.
        p.extend_from_slice(&202u32.to_le_bytes());
        p.extend_from_slice(&1i32.to_le_bytes());
        p.extend_from_slice(&2i32.to_le_bytes());
        p.extend_from_slice(&33u16.to_le_bytes());
        p.push(0x82);
        p.push(0x04);
        p.extend_from_slice(&[0xff, 0xff, 0xff]);
        p.extend_from_slice(&0x1122_3344u32.to_le_bytes());

        // No optional fields: packed colour defaults to white.
        p.extend_from_slice(&303u32.to_le_bytes());
        p.extend_from_slice(&5i32.to_le_bytes());
        p.extend_from_slice(&6i32.to_le_bytes());
        p.extend_from_slice(&44u16.to_le_bytes());
        p.push(0x00);
        p.extend_from_slice(&0u32.to_le_bytes());
        p.extend_from_slice(&2u16.to_le_bytes());
        p.extend_from_slice(&8u32.to_le_bytes());
        p.extend_from_slice(&0xdead_beefu32.to_le_bytes());

        let Decoded::Update {
            eaten,
            cells,
            removed,
        } = decode_inner(&p, PROTOCOL_VERSION).unwrap()
        else {
            panic!("expected update");
        };
        assert_eq!(eaten, vec![(7, 8), (9, 10)]);
        assert_eq!(removed, vec![8, 0xdead_beef]);
        assert_eq!(cells.len(), 3);

        let c = &cells[0];
        assert_eq!((c.id, c.x, c.y, c.size), (101, -321.0, 654.0, 77.0));
        assert_eq!((c.r, c.g, c.b, c.color), (0x12, 0x34, 0xab, 0x1234ab));
        assert_eq!((c.has_color, c.has_name, c.has_skin), (true, true, true));
        assert_eq!((c.name.as_str(), c.skin.as_str()), ("hunter", "ghost"));
        assert_eq!((c.flags, c.extended_flags), (0xbf, 0));
        assert!(c.is_virus && c.is_agitated && c.is_ejected && c.is_food);
        assert_eq!(c.player_id, None);

        let c = &cells[1];
        assert_eq!(
            (c.color, c.has_color, c.has_name, c.has_skin),
            (0xffffff, true, false, false)
        );
        assert!(c.is_food && !c.is_virus && !c.is_ejected);
        assert_eq!((c.extended_flags, c.player_id), (0x04, Some(0x1122_3344)));

        let c = &cells[2];
        assert_eq!(
            (c.id, c.color, c.has_color, c.has_name, c.has_skin),
            (303, 0xffffff, false, false, false)
        );
        assert!(c.name.is_empty() && c.skin.is_empty());
        assert!(!c.is_virus && !c.is_agitated && !c.is_ejected && !c.is_food);
        assert_eq!(c.player_id, None);
    }
    #[test]
    fn position_and_border_metadata_decode() {
        let mut p = vec![0x11];
        p.extend_from_slice(&12.5f32.to_le_bytes());
        p.extend_from_slice(&(-7.25f32).to_le_bytes());
        p.extend_from_slice(&0.75f32.to_le_bytes());
        match decode_inner(&p, PROTOCOL_VERSION).unwrap() {
            Decoded::Position { x, y, scale } => assert_eq!((x, y, scale), (12.5, -7.25, 0.75)),
            other => panic!("expected position, got {other:?}"),
        }

        let mut p = vec![0x40];
        for v in [-111.5f64, 222.25, 333.75, 444.5] {
            p.extend_from_slice(&v.to_le_bytes());
        }
        p.extend_from_slice(&7u32.to_le_bytes());
        p.extend_from_slice(b"arena-1\0");
        match decode_inner(&p, PROTOCOL_VERSION).unwrap() {
            Decoded::Border {
                min_x,
                min_y,
                max_x,
                max_y,
                game_mode,
                server_name,
            } => {
                assert_eq!(
                    (min_x, min_y, max_x, max_y),
                    (-111.5, 222.25, 333.75, 444.5)
                );
                assert_eq!((game_mode, server_name.as_str()), (Some(7), "arena-1"));
            }
            other => panic!("expected border, got {other:?}"),
        }
    }
    #[test]
    fn malformed_updates_are_rejected_not_partially_read() {
        // Eaten count declares two pairs but only one pair follows.
        let mut p = vec![0x10];
        p.extend_from_slice(&2u16.to_le_bytes());
        p.extend_from_slice(&7u32.to_le_bytes());
        p.extend_from_slice(&8u32.to_le_bytes());
        assert!(decode_inner(&p, PROTOCOL_VERSION).is_err());

        // Cell list without the zero terminator is truncated.
        let mut p = vec![0x10];
        p.extend_from_slice(&0u16.to_le_bytes());
        p.extend_from_slice(&101u32.to_le_bytes());
        p.extend_from_slice(&0i32.to_le_bytes());
        p.extend_from_slice(&0i32.to_le_bytes());
        p.extend_from_slice(&10u16.to_le_bytes());
        p.push(0x00);
        assert!(decode_inner(&p, PROTOCOL_VERSION).is_err());

        // Unterminated name string.
        let mut p = vec![0x10];
        p.extend_from_slice(&0u16.to_le_bytes());
        p.extend_from_slice(&101u32.to_le_bytes());
        p.extend_from_slice(&0i32.to_le_bytes());
        p.extend_from_slice(&0i32.to_le_bytes());
        p.extend_from_slice(&10u16.to_le_bytes());
        p.push(0x08); // has_name, not food so no extended flags byte
        p.extend_from_slice(b"hunter");
        assert!(decode_inner(&p, PROTOCOL_VERSION).is_err());

        // Removed count does not match the remaining bytes.
        let mut p = vec![0x10];
        p.extend_from_slice(&0u16.to_le_bytes());
        p.extend_from_slice(&0u32.to_le_bytes()); // cell terminator
        p.extend_from_slice(&2u16.to_le_bytes());
        p.extend_from_slice(&8u32.to_le_bytes());
        assert!(decode_inner(&p, PROTOCOL_VERSION).is_err());

        // Trailing garbage after a complete removed list.
        let mut p = vec![0x10];
        p.extend_from_slice(&0u16.to_le_bytes());
        p.extend_from_slice(&0u32.to_le_bytes());
        p.extend_from_slice(&1u16.to_le_bytes());
        p.extend_from_slice(&8u32.to_le_bytes());
        p.push(0xaa);
        assert!(decode_inner(&p, PROTOCOL_VERSION).is_err());

        // Trailing bytes on fixed-layout opcodes.
        assert!(decode_inner(&[0x12, 0x00], PROTOCOL_VERSION).is_err());
        let mut p = vec![0x11];
        p.extend_from_slice(&[0u8; 13]);
        assert!(decode_inner(&p, PROTOCOL_VERSION).is_err());
        let mut p = vec![0x20];
        p.extend_from_slice(&[1, 0, 0, 0, 2]);
        assert!(decode_inner(&p, PROTOCOL_VERSION).is_err());

        // Border with a truncated game_mode, and an unterminated server name.
        let mut p = vec![0x40];
        p.extend_from_slice(&[0u8; 34]);
        assert!(decode_inner(&p, PROTOCOL_VERSION).is_err());
        let mut p = vec![0x40];
        for v in [0.0f64, 0.0, 100.0, 100.0] {
            p.extend_from_slice(&v.to_le_bytes());
        }
        p.extend_from_slice(&1u32.to_le_bytes());
        p.extend_from_slice(b"arena");
        assert!(decode_inner(&p, PROTOCOL_VERSION).is_err());
    }
    #[test]
    fn lz4_expected_over_cap_is_rejected_before_allocation() {
        assert!(decompress_block(&[], MAX_LZ4_OUTPUT + 1).is_err());
        assert!(decompress_block(&[], usize::MAX).is_err());
        // A literal-only block still decodes.
        assert_eq!(
            decompress_block(&[0x30, b'a', b'b', b'c'], 3).unwrap(),
            b"abc"
        );
    }
    #[test]
    fn outbound_nick_and_pong_are_bounded() {
        assert!(pkt_spawn_checked("a\0b").is_err());
        assert!(pkt_spawn_checked(&"x".repeat(MAX_NICK_BYTES + 1)).is_err());
        assert_eq!(pkt_spawn("a\0b"), b"\0a\0".to_vec());
        let long = pkt_spawn(&"x".repeat(MAX_NICK_BYTES + 50));
        assert_eq!(long.len(), MAX_NICK_BYTES + 2);
        assert!(pkt_pong_checked(&vec![0u8; MAX_PONG_ECHO_BYTES + 1]).is_err());
        assert_eq!(
            pkt_pong(&vec![7u8; MAX_PONG_ECHO_BYTES + 10]).len(),
            MAX_PONG_ECHO_BYTES + 1
        );
    }
    #[test]
    fn empty_encrypt_does_not_advance_rolling_key() {
        let mut a = OutCipher::default();
        a.initialize(0x1234_5678);
        assert!(a.encrypt(&[]).unwrap().is_empty());
        let mut b = OutCipher::default();
        b.initialize(0x1234_5678);
        assert_eq!(
            a.encrypt(&[0, 0, 0, 0]).unwrap(),
            b.encrypt(&[0, 0, 0, 0]).unwrap()
        );
    }
    fn hex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }
}

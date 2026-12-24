//! Only the native host starts a job. Binary inputs and outputs stay in pipes.
use probe::MEDIA;
use probe::transport::{attribute, fetch_endpoint, framed, framed_stream, line, printer_uri, valid_host, valid_path};
use std::io::{self, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver};
use std::thread;
use std::time::{Duration, Instant};

type Result<T> = std::result::Result<T, i32>;
const UNCERTAIN: i32 = 11;
const STOPPED: i32 = 12;
const FAILED: i32 = 13;
static STOP: AtomicBool = AtomicBool::new(false);
fn stopped() -> bool { STOP.load(Ordering::Acquire) }

fn env_u16(key: &str, default: u16) -> u16 {
    std::env::var(key).ok().and_then(|s| s.parse().ok()).filter(|&p| p > 0).unwrap_or(default)
}

fn env_path(key: &str, default: &str) -> String {
    std::env::var(key).ok().filter(|s| valid_path(s)).unwrap_or_else(|| default.to_string())
}

fn allow_loopback() -> bool {
    std::env::var("PRINTLOCAL_ALLOW_LOOPBACK").as_deref() == Ok("1")
}

/// Ouvre la connexion et envoie les en-têtes ; `length` est la taille du corps qui suivra.
fn open(ip: Ipv4Addr, port: u16, method: &str, path: &str, content_type: &str, length: u64, loopback: bool) -> Result<TcpStream> {
    if !valid_host(ip, port, loopback) || !valid_path(path) { return Err(10); }
    let mut s = TcpStream::connect_timeout(&SocketAddr::from((ip,port)), Duration::from_secs(5)).map_err(|_| UNCERTAIN)?;
    let t = Some(Duration::from_secs(45));
    s.set_read_timeout(t).map_err(|_| UNCERTAIN)?;
    s.set_write_timeout(t).map_err(|_| UNCERTAIN)?;
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: {ip}:{port}\r\nConnection: close\r\nContent-Type: {content_type}\r\nContent-Length: {length}\r\n\r\n"
    );
    s.write_all(head.as_bytes()).map_err(|_| UNCERTAIN)?;
    Ok(s)
}

fn connection(ip: Ipv4Addr, port: u16, method: &str, path: &str, content_type: &str, data: &[u8], loopback: bool) -> Result<BufReader<TcpStream>> {
    let mut s = open(ip, port, method, path, content_type, data.len() as u64, loopback)?;
    s.write_all(data).map_err(|_| UNCERTAIN)?;
    Ok(BufReader::new(s))
}

const BLOCK: usize = 16 * 1024;

/// Recopie `size` octets de `src` vers `dst` par blocs de 16 Kio. Avec `tail`, les deux derniers
/// octets sont retenus et ne partent que s'ils correspondent : sinon l'envoi reste incomplet
/// et l'imprimante abandonne la requête (Content-Length non atteint).
fn copy_body(src: &mut (impl Read + ?Sized), dst: &mut impl Write, size: usize, tail: Option<[u8; 2]>) -> Result<()> {
    let hold = if tail.is_some() { 2 } else { 0 };
    if size < hold { return Err(14); }
    let mut block = [0u8; BLOCK];
    let mut left = size - hold;
    while left > 0 {
        let k = left.min(BLOCK);
        src.read_exact(&mut block[..k]).map_err(|_| UNCERTAIN)?;
        dst.write_all(&block[..k]).map_err(|_| UNCERTAIN)?;
        left -= k;
    }
    if let Some(want) = tail {
        let mut last = [0u8; 2];
        src.read_exact(&mut last).map_err(|_| UNCERTAIN)?;
        if last != want { return Err(14); }
        dst.write_all(&last).map_err(|_| UNCERTAIN)?;
    }
    Ok(())
}

/// Corps lu au fil de l'eau : `size` octets pris sur `source`, avec la vérification de fin éventuelle.
struct Streamed<'a> { source: &'a mut dyn Read, size: usize, tail: Option<[u8; 2]> }

/// Print-Job : en-têtes IPP, morceaux déjà en mémoire, puis le reste en flux.
fn submit(ip: Ipv4Addr, opts: &JobOpts, mode: u8, parts: &[&[u8]], streamed: Option<Streamed>, loopback: bool) -> Result<u32> {
    let head = ipp_head(ip, 2, 0, mode, opts);
    let total = head.len() as u64 + parts.iter().map(|p| p.len() as u64).sum::<u64>() + streamed.as_ref().map_or(0, |s| s.size as u64);
    let mut s = open(ip, opts.port, "POST", opts.path, "application/ipp", total, loopback)?;
    s.write_all(&head).map_err(|_| UNCERTAIN)?;
    for part in parts { s.write_all(part).map_err(|_| UNCERTAIN)?; }
    if let Some(Streamed { source, size, tail }) = streamed { copy_body(source, &mut s, size, tail)?; }
    answer(&framed(BufReader::new(s), 262144).map_err(|_| UNCERTAIN)?, 2)
}

const MEDIA_PT: [(u32, u32); 15] = [
    (595, 842), (420, 595), (612, 792), (298, 420),
    (842, 1191), (612, 1008), (522, 756), (516, 729),
    (288, 432), (360, 504), (576, 720), (283, 420),
    (312, 624), (323, 459), (297, 684),
];

struct JobOpts<'a> {
    port: u16,
    path: &'a str,
    format: &'a str,
    sides: &'a str,
    send_media: bool,
    send_quality: bool,
    color_mode: Option<&'a str>,
}

fn ipp(ip: Ipv4Addr, op: u8, id: u32, payload: &[u8], mode: u8, opts: &JobOpts) -> Vec<u8> {
    let mut b = ipp_head(ip, op, id, mode, opts);
    b.extend(payload);
    b
}

/// Requête IPP jusqu'au marqueur de fin d'attributs ; le document suit.
fn ipp_head(ip: Ipv4Addr, op: u8, id: u32, mode: u8, opts: &JobOpts) -> Vec<u8> {
    let mut b = vec![1, 1, 0, op, 0, 0, 0, 1, 1];
    attribute(&mut b, 71, "attributes-charset", "utf-8");
    attribute(&mut b, 72, "attributes-natural-language", "en");
    attribute(&mut b, 69, "printer-uri", &printer_uri(ip, opts.port, opts.path));
    if op != 2 {
        b.extend(b"\x21\x00\x06job-id\x00\x04");
        b.extend(id.to_be_bytes());
    }
    attribute(&mut b, 66, "requesting-user-name", "PrintLocal");
    if op == 2 {
        attribute(&mut b, 66, "job-name", "PrintLocal");
        attribute(&mut b, 73, "document-format", opts.format);
        b.push(2);
        b.extend(b"\x21\x00\x06copies\x00\x04\x00\x00\x00\x01");
        attribute(&mut b, 68, "sides", opts.sides);
        if opts.send_media {
            attribute(&mut b, 68, "media", MEDIA[((mode >> 1) & 15) as usize]);
        }
        let quality = mode >> 5;
        if opts.send_quality && quality > 0 {
            b.extend(b"\x23\x00\x0dprint-quality\x00\x04\0\0\0");
            b.push(quality);
        }
        if let Some(cm) = opts.color_mode {
            attribute(&mut b, 68, "print-color-mode", cm);
        }
    } else if op == 9 {
        attribute(&mut b, 68, "requested-attributes", "job-state");
    }
    b.push(3);
    b
}

fn field<'a>(buf: &mut &'a [u8]) -> Option<&'a [u8]> {
    let n = u16::from_be_bytes(buf.get(..2)?.try_into().ok()?) as usize;
    let v = buf.get(2..2 + n)?;
    *buf = &buf[n + 2..];
    Some(v)
}

fn answer(data: &[u8], op: u8) -> Result<u32> {
    if data.len() < 9 || data[0] != 1 || data[4..9] != [0, 0, 0, 1, 1] { return Err(UNCERTAIN); }
    if data[2] != 0 { return Err(if op == 2 { FAILED } else { UNCERTAIN }); }
    let mut buf = &data[9..];
    let mut group = 1;
    let mut found = None;
    while let Some((&tag, rest)) = buf.split_first() {
        buf = rest;
        if tag == 3 { return if op == 8 { Ok(0) } else { found.ok_or(UNCERTAIN) }; }
        if tag < 16 { group = tag; continue; }
        let key = field(&mut buf).ok_or(UNCERTAIN)?;
        let value = field(&mut buf).ok_or(UNCERTAIN)?;
        if group == 2 && ((op == 2 && tag == 33 && key == b"job-id") || (op == 9 && tag == 35 && key == b"job-state")) {
            let n = u32::from_be_bytes(value.try_into().map_err(|_| UNCERTAIN)?);
            if n == 0 || n > i32::MAX as u32 || found.is_some() { return Err(UNCERTAIN); }
            found = Some(n);
        }
    }
    Err(UNCERTAIN)
}

fn send(ip: Ipv4Addr, op: u8, id: u32, data: &[u8], mode: u8, opts: &JobOpts, loopback: bool) -> Result<u32> {
    let stream = connection(ip, opts.port, "POST", opts.path, "application/ipp", &ipp(ip, op, id, data, mode, opts), loopback)?;
    answer(&framed(stream, 262144).map_err(|_| UNCERTAIN)?, op)
}

fn monitor(mut request: impl FnMut(u8) -> Result<u32>, cancel: impl Fn() -> bool, wait: impl Fn(), tries: u32) -> Result<()> {
    let mut sent = false;
    for _ in 0..tries {
        if cancel() && !sent { let _ = request(8); sent = true; }
        match request(9)? {
            9 => return Ok(()),
            7 => return Err(STOPPED),
            8 => return Err(FAILED),
            3..=6 => wait(),
            _ => return Err(UNCERTAIN),
        }
    }
    Err(UNCERTAIN)
}

fn jpeg_info(jpeg: &[u8]) -> Option<(u16, u16, u8)> {
    if jpeg.len() < 4 || jpeg[0] != 0xFF || jpeg[1] != 0xD8 { return None; }
    let mut i = 2usize;
    while i + 3 < jpeg.len() {
        while i < jpeg.len() && jpeg[i] != 0xFF { i += 1; }
        while i < jpeg.len() && jpeg[i] == 0xFF { i += 1; }
        if i >= jpeg.len() { break; }
        let m = jpeg[i];
        i += 1;
        if m == 0xD9 || m == 0xDA { break; }
        if m == 0x01 || (0xD0..=0xD7).contains(&m) { continue; }
        if i + 2 > jpeg.len() { break; }
        let seg_len = u16::from_be_bytes([jpeg[i], jpeg[i + 1]]) as usize;
        if seg_len < 2 || i + seg_len > jpeg.len() { break; }
        if matches!(m, 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF) && seg_len >= 8 {
            let h = u16::from_be_bytes([jpeg[i + 3], jpeg[i + 4]]);
            let w = u16::from_be_bytes([jpeg[i + 5], jpeg[i + 6]]);
            let comp = jpeg[i + 7];
            if w > 0 && h > 0 && matches!(comp, 1 | 3 | 4) {
                return Some((w, h, comp));
            }
        }
        i += seg_len;
    }
    None
}

fn jpeg_to_pdf(jpeg: &[u8], media_idx: usize) -> Result<Vec<u8>> {
    let (iw, ih, comp) = jpeg_info(jpeg).ok_or(14)?;
    let (pw, ph) = MEDIA_PT.get(media_idx).copied().unwrap_or(MEDIA_PT[0]);
    let margin = 18.0f64;
    let avail_w = (pw as f64 - 2.0 * margin).max(1.0);
    let avail_h = (ph as f64 - 2.0 * margin).max(1.0);
    let scale = (avail_w / iw as f64).min(avail_h / ih as f64);
    let dw = iw as f64 * scale;
    let dh = ih as f64 * scale;
    let dx = (pw as f64 - dw) / 2.0;
    let dy = (ph as f64 - dh) / 2.0;
    let cs = match comp { 1 => "/DeviceGray", 4 => "/DeviceCMYK", _ => "/DeviceRGB" };
    let content = format!("q\n{dw:.2} 0 0 {dh:.2} {dx:.2} {dy:.2} cm\n/Im0 Do\nQ\n");

    let mut pdf = Vec::with_capacity(jpeg.len() + 1024);
    pdf.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");
    let mut offsets = [0usize; 6];
    let push_obj = |buf: &mut Vec<u8>, offsets: &mut [usize; 6], id: usize, body: &[u8]| {
        offsets[id] = buf.len();
        buf.extend_from_slice(format!("{id} 0 obj\n").as_bytes());
        buf.extend_from_slice(body);
        buf.extend_from_slice(b"\nendobj\n");
    };
    push_obj(&mut pdf, &mut offsets, 1, b"<< /Type /Catalog /Pages 2 0 R >>");
    push_obj(&mut pdf, &mut offsets, 2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
    push_obj(
        &mut pdf,
        &mut offsets,
        3,
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {pw} {ph}] /Resources << /XObject << /Im0 4 0 R >> >> /Contents 5 0 R >>").as_bytes(),
    );
    offsets[4] = pdf.len();
    pdf.extend_from_slice(
        format!(
            "4 0 obj\n<< /Type /XObject /Subtype /Image /Width {iw} /Height {ih} /ColorSpace {cs} /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n",
            jpeg.len()
        )
        .as_bytes(),
    );
    pdf.extend_from_slice(jpeg);
    pdf.extend_from_slice(b"\nendstream\nendobj\n");
    push_obj(
        &mut pdf,
        &mut offsets,
        5,
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).as_bytes(),
    );
    let xref = pdf.len();
    pdf.extend_from_slice(b"xref\n0 6\n0000000000 65535 f \n");
    for off in &offsets[1..6] {
        pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(format!("trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").as_bytes());
    Ok(pdf)
}

fn packbits_lines(out: &mut Vec<u8>, pixels: &[u8], w: usize, h: usize, bpp: usize) {
    let row_bytes = w * bpp;
    let mut y = 0usize;
    while y < h {
        let row = &pixels[y * row_bytes..(y + 1) * row_bytes];
        let mut rep = 1usize;
        while rep < 256 && y + rep < h && &pixels[(y + rep) * row_bytes..(y + rep + 1) * row_bytes] == row {
            rep += 1;
        }
        out.push((rep - 1) as u8);
        let mut x = 0usize;
        while x < w {
            let cur = &row[x * bpp..(x + 1) * bpp];
            let mut same = 1usize;
            while same < 128 && x + same < w && &row[(x + same) * bpp..(x + same + 1) * bpp] == cur {
                same += 1;
            }
            if same >= 2 || x + 1 == w {
                out.push((same - 1) as u8);
                out.extend_from_slice(cur);
                x += same;
            } else {
                let mut lit = 1usize;
                while lit < 128 && x + lit < w {
                    if x + lit + 1 < w && row[(x + lit) * bpp..(x + lit + 1) * bpp] == row[(x + lit + 1) * bpp..(x + lit + 2) * bpp] {
                        break;
                    }
                    lit += 1;
                }
                if lit == 1 {
                    out.push(0);
                    out.extend_from_slice(cur);
                } else {
                    out.push((257 - lit) as u8);
                    out.extend_from_slice(&row[x * bpp..(x + lit) * bpp]);
                }
                x += lit;
            }
        }
        y += rep;
    }
}

/// Page brute déjà compressée en PackBits, prête pour PWG Raster ou URF.
struct Page { w: u32, h: u32, dpi: u16, gray: bool, body: Vec<u8> }

const RAW_PAGE_LIMIT: usize = 64 * 1024 * 1024;
// Sur 32 bits, l'espace d'adressage est plus court : on borne plus tôt les pages compressées gardées en mémoire.
#[cfg(target_pointer_width = "32")]
const COMPRESSED_LIMIT: usize = 64 * 1024 * 1024;
#[cfg(not(target_pointer_width = "32"))]
const COMPRESSED_LIMIT: usize = 128 * 1024 * 1024;

fn take(input: &mut impl Read, buf: &mut [u8], remaining: &mut usize) -> Result<()> {
    if buf.len() > *remaining { return Err(14); }
    input.read_exact(buf).map_err(|_| 10)?;
    *remaining -= buf.len();
    Ok(())
}

/// Lit un flux PLR0 (une page) ou PLRM (plusieurs pages) de `total` octets.
/// Chaque page est compressée dès sa lecture : seule une page brute est en mémoire.
fn read_raw_pages(input: &mut impl Read, total: usize) -> Result<Vec<Page>> {
    let mut remaining = total;
    let mut magic = [0u8; 4];
    take(input, &mut magic, &mut remaining)?;
    let mut pending_magic = None;
    let count = match &magic {
        b"PLRM" => {
            let mut n = [0u8; 2];
            take(input, &mut n, &mut remaining)?;
            u16::from_be_bytes(n) as usize
        }
        b"PLR0" => { pending_magic = Some(magic); 1 }
        _ => return Err(14),
    };
    if count == 0 || count > 1000 { return Err(14); }
    let (mut pages, mut used, mut raw) = (Vec::with_capacity(count), 0usize, Vec::new());
    for _ in 0..count {
        let mut head = [0u8; 15];
        match pending_magic.take() {
            Some(m) => { head[..4].copy_from_slice(&m); take(input, &mut head[4..], &mut remaining)?; }
            None => take(input, &mut head, &mut remaining)?,
        }
        if &head[..4] != b"PLR0" { return Err(14); }
        let w = u32::from_be_bytes(head[4..8].try_into().unwrap());
        let h = u32::from_be_bytes(head[8..12].try_into().unwrap());
        let dpi = u16::from_be_bytes(head[12..14].try_into().unwrap());
        let gray = head[14] & 1 == 1;
        let bpp = if gray { 1usize } else { 3usize };
        if w == 0 || h == 0 || dpi == 0 { return Err(14); }
        let len = (w as usize).checked_mul(h as usize).and_then(|n| n.checked_mul(bpp)).ok_or(14)?;
        if len > RAW_PAGE_LIMIT { return Err(14); }
        raw.resize(len, 0);
        take(input, &mut raw, &mut remaining)?;
        let mut body = Vec::new();
        packbits_lines(&mut body, &raw, w as usize, h as usize, bpp);
        used += body.len();
        if used > COMPRESSED_LIMIT { return Err(14); }
        pages.push(Page { w, h, dpi, gray, body });
    }
    if remaining != 0 { return Err(14); }
    Ok(pages)
}

/// En-têtes PWG Raster : le préfixe `RaS2`, puis un en-tête de 1796 octets par page.
fn pwg_headers(pages: &[Page], media_idx: usize, quality: u8, sides: &str) -> Vec<Vec<u8>> {
    let put_u32 = |buf: &mut [u8], off: usize, v: u32| buf[off..off + 4].copy_from_slice(&v.to_be_bytes());
    let (pw, ph) = MEDIA_PT.get(media_idx).copied().unwrap_or(MEDIA_PT[0]);
    let name = MEDIA.get(media_idx).copied().unwrap_or(MEDIA[0]).as_bytes();
    let nlen = name.len().min(63);
    let mut out = vec![b"RaS2".to_vec()];
    for &Page { w, h, dpi, gray, .. } in pages {
        let bpp = if gray { 1usize } else { 3usize };
        let mut hdr = [0u8; 1796];
        // MediaClass : « PwgRaster » est obligatoire en PWG 5102.4 (comme dans libcups).
        hdr[..9].copy_from_slice(b"PwgRaster");
        put_u32(&mut hdr, 272, u32::from(sides != "one-sided"));
        put_u32(&mut hdr, 276, dpi as u32);
        put_u32(&mut hdr, 280, dpi as u32);
        put_u32(&mut hdr, 340, 1);
        put_u32(&mut hdr, 352, pw);
        put_u32(&mut hdr, 356, ph);
        put_u32(&mut hdr, 368, u32::from(sides == "two-sided-short-edge"));
        put_u32(&mut hdr, 372, w);
        put_u32(&mut hdr, 376, h);
        put_u32(&mut hdr, 384, 8);
        put_u32(&mut hdr, 388, (bpp * 8) as u32);
        put_u32(&mut hdr, 392, w * bpp as u32);
        put_u32(&mut hdr, 400, if gray { 18 } else { 19 });
        put_u32(&mut hdr, 420, bpp as u32);
        hdr[428..432].copy_from_slice(&(pw as f32).to_be_bytes());
        hdr[432..436].copy_from_slice(&(ph as f32).to_be_bytes());
        put_u32(&mut hdr, 452, pages.len() as u32);
        put_u32(&mut hdr, 456, 1);
        put_u32(&mut hdr, 460, 1);
        put_u32(&mut hdr, 484, u32::from(quality));
        hdr[1732..1732 + nlen].copy_from_slice(&name[..nlen]);
        out.push(hdr.to_vec());
    }
    out
}

/// En-têtes URF : le préfixe `UNIRAST` et le nombre de pages, puis 32 octets par page.
fn urf_headers(pages: &[Page], quality: u8, sides: &str) -> Vec<Vec<u8>> {
    let mut prefix = b"UNIRAST\0".to_vec();
    prefix.extend_from_slice(&(pages.len() as u32).to_be_bytes());
    let mut out = vec![prefix];
    for &Page { w, h, dpi, gray, .. } in pages {
        let bpp = if gray { 1usize } else { 3usize };
        let mut hdr = [0u8; 32];
        hdr[0] = (bpp * 8) as u8;
        hdr[1] = if gray { 0 } else { 1 };
        hdr[2] = match sides { "two-sided-short-edge" => 2, "two-sided-long-edge" => 3, _ => 1 };
        hdr[3] = quality;
        hdr[12..16].copy_from_slice(&w.to_be_bytes());
        hdr[16..20].copy_from_slice(&h.to_be_bytes());
        hdr[20..24].copy_from_slice(&(dpi as u32).to_be_bytes());
        out.push(hdr.to_vec());
    }
    out
}

/// Entrelace préfixe, en-têtes et corps de pages, sans copier les pages : l'envoi se fait par morceaux.
fn raster_parts<'a>(headers: &'a [Vec<u8>], pages: &'a [Page]) -> Vec<&'a [u8]> {
    let mut parts = vec![&headers[0][..]];
    for (header, page) in headers[1..].iter().zip(pages) {
        parts.push(header);
        parts.push(&page.body);
    }
    parts
}

#[cfg(test)]
fn encode_pages_pwg(pages: &[Page], media_idx: usize, quality: u8, sides: &str) -> Vec<u8> {
    raster_parts(&pwg_headers(pages, media_idx, quality, sides), pages).concat()
}

#[cfg(test)]
fn encode_pages_urf(pages: &[Page], quality: u8, sides: &str) -> Vec<u8> {
    raster_parts(&urf_headers(pages, quality, sides), pages).concat()
}

#[cfg(test)]
fn encode_pwg_raster(raw: &[u8], media_idx: usize, quality: u8, sides: &str) -> Result<Vec<u8>> {
    Ok(encode_pages_pwg(&read_raw_pages(&mut &raw[..], raw.len())?, media_idx, quality, sides))
}

#[cfg(test)]
fn encode_urf(raw: &[u8], quality: u8, sides: &str) -> Result<Vec<u8>> {
    Ok(encode_pages_urf(&read_raw_pages(&mut &raw[..], raw.len())?, quality, sides))
}

fn settings(dpi: u32, gray: bool, source: &str, max_w: u32, max_h: u32) -> Result<String> {
    if ![75, 100, 150, 200, 300, 600].contains(&dpi) { return Err(10); }
    let mode = if gray { "Grayscale8" } else { "RGB24" };
    let w = 2480u32.min(max_w.max(300));
    let h = 3508u32.min(max_h.max(300));
    let (input, duplex) = match source {
        "adf" => ("Feeder", ""),
        "adf-duplex" => ("Feeder", "<scan:Duplex>true</scan:Duplex>"),
        _ => ("Platen", ""),
    };
    Ok(format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<scan:ScanSettings xmlns:scan="http://schemas.hp.com/imaging/escl/2011/05/03" xmlns:pwg="http://www.pwg.org/schemas/2010/12/sm">
<pwg:Version>2.0</pwg:Version><scan:Intent>Document</scan:Intent>
<pwg:ScanRegions><pwg:ScanRegion><pwg:Height>{h}</pwg:Height><pwg:Width>{w}</pwg:Width><pwg:XOffset>0</pwg:XOffset><pwg:YOffset>0</pwg:YOffset></pwg:ScanRegion></pwg:ScanRegions>
<pwg:InputSource>{input}</pwg:InputSource>{duplex}<scan:ColorMode>{mode}</scan:ColorMode><scan:XResolution>{dpi}</scan:XResolution><scan:YResolution>{dpi}</scan:YResolution><pwg:DocumentFormat>image/jpeg</pwg:DocumentFormat></scan:ScanSettings>"#
    ))
}

fn location(mut stream: impl std::io::BufRead, base: &str) -> Result<String> {
    let first = line(&mut stream).map_err(|_| UNCERTAIN)?;
    match first.split_whitespace().nth(1) {
        Some("201") => (),
        Some(code) if code.starts_with('4') => return Err(FAILED),
        _ => return Err(UNCERTAIN),
    }
    let clean_base = base.trim_end_matches('/');
    let needle = format!("{clean_base}/ScanJobs/");
    let mut path = None;
    for _ in 0..64 {
        let h = line(&mut stream).map_err(|_| UNCERTAIN)?;
        if h.is_empty() { return path.ok_or(UNCERTAIN); }
        if let Some((key, value)) = h.split_once(':') {
            if key.eq_ignore_ascii_case("location") {
                let (_, id) = value.trim().split_once(&needle).ok_or(UNCERTAIN)?;
                if path.is_some() || id.is_empty() || id.len() > 128 || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
                    return Err(UNCERTAIN);
                }
                path = Some(format!("{clean_base}/ScanJobs/{id}"));
            }
        }
    }
    Err(UNCERTAIN)
}

/// Suit les octets d'un JPEG qui défile : début FF D8 vérifié au fil de l'eau, fin FF D9 à la clôture.
struct Jpeg { head: usize, tail: [u8; 2], len: u64 }

impl Jpeg {
    fn new() -> Self { Jpeg { head: 0, tail: [0; 2], len: 0 } }
    fn feed(&mut self, block: &[u8]) -> bool {
        for &byte in block {
            if self.head >= 2 { break; }
            if byte != [255, 216][self.head] { return false; }
            self.head += 1;
        }
        let n = block.len();
        self.tail = match n { 0 => self.tail, 1 => [self.tail[1], block[0]], _ => [block[n - 2], block[n - 1]] };
        self.len += n as u64;
        true
    }
    fn complete(&self) -> bool { self.head == 2 && self.len >= 4 && self.tail == [255, 217] }
}

fn scan(ip: Ipv4Addr, port: u16, base: &str, xml: &str, loopback: bool) -> Result<()> {
    let clean_base = base.trim_end_matches('/');
    let jobs_path = format!("{clean_base}/ScanJobs");
    let path = location(connection(ip, port, "POST", &jobs_path, "text/xml", xml.as_bytes(), loopback)?, clean_base)?;
    let next = format!("{path}/NextDocument");
    // La page est recopiée sur la sortie au fil de la réception : 16 Kio de mémoire, quelle que soit sa taille.
    // Seul un code de sortie nul garantit une image complète ; l'hôte écarte tout le reste.
    let worker = thread::spawn(move || -> Result<()> {
        let stream = connection(ip, port, "GET", &next, "text/xml", &[], loopback)?;
        let mut out = io::stdout().lock();
        let mut jpeg = Jpeg::new();
        framed_stream(stream, 48 * 1024 * 1024, |block| {
            if !jpeg.feed(block) { return Err(io::ErrorKind::InvalidData.into()); }
            out.write_all(block)
        }).map_err(|_| UNCERTAIN)?;
        if !jpeg.complete() { return Err(UNCERTAIN); }
        out.flush().map_err(|_| UNCERTAIN)
    });
    let start = Instant::now();
    while !worker.is_finished() {
        if stopped() {
            let mut r = connection(ip, port, "DELETE", &path, "text/xml", &[], loopback)?;
            let status = line(&mut r).map_err(|_| UNCERTAIN)?;
            return Err(if matches!(status.split_whitespace().nth(1), Some("200" | "204")) { STOPPED } else { UNCERTAIN });
        }
        if start.elapsed() > Duration::from_secs(150) { return Err(UNCERTAIN); }
        thread::sleep(Duration::from_millis(150));
    }
    worker.join().map_err(|_| UNCERTAIN)?
}

/// Corps de la requête lu depuis le fil d'entrée : blocs de 16 Kio, quatre au plus en attente.
struct Feed { rx: Receiver<Vec<u8>>, cur: Vec<u8>, pos: usize }

impl Read for Feed {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() { return Ok(0); }
        if self.pos == self.cur.len() {
            match self.rx.recv() {
                Ok(block) => { self.cur = block; self.pos = 0; }
                Err(_) => return Ok(0),
            }
        }
        let n = out.len().min(self.cur.len() - self.pos);
        out[..n].copy_from_slice(&self.cur[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

/// Un seul lecteur de l'entrée standard : les `size` octets du document, puis l'octet d'annulation.
/// L'annulation reste ainsi observée pendant le contrôle de l'imprimante, sans mettre le document en mémoire.
fn feed_stdin(size: usize) -> Feed {
    let (tx, rx) = sync_channel::<Vec<u8>>(4);
    thread::spawn(move || {
        let mut stdin = io::stdin().lock();
        let mut left = size;
        while left > 0 {
            let mut block = vec![0u8; left.min(BLOCK)];
            if stdin.read_exact(&mut block).is_err() { return; }
            left -= block.len();
            if tx.send(block).is_err() { return; }
        }
        drop(tx);
        let mut b = [0];
        if stdin.read_exact(&mut b).is_ok() { STOP.store(true, Ordering::Release); }
    });
    Feed { rx, cur: Vec::new(), pos: 0 }
}

pub fn run(action: &str) -> Result<()> {
    let mut header = [0u8; 11];
    std::io::stdin().read_exact(&mut header).map_err(|_| 10)?;
    let ip = Ipv4Addr::new(header[0], header[1], header[2], header[3]);
    let mode = header[4];
    let gray = mode & 1 == 1;
    let dpi = u16::from_be_bytes([header[5], header[6]]) as u32;
    let size = u32::from_be_bytes(header[7..].try_into().unwrap()) as usize;
    let ipp_port = env_u16("PRINTLOCAL_IPP_PORT", 631);
    let ipp_path = env_path("PRINTLOCAL_IPP_PATH", "/ipp/print");
    let escl_port = env_u16("PRINTLOCAL_ESCL_PORT", 80);
    let escl_base = env_path("PRINTLOCAL_ESCL_PATH", "/eSCL");
    let loopback = allow_loopback();
    let max_size = 44 * 1024 * 1024;
    if !valid_host(ip, if action == "scan" { escl_port } else { ipp_port }, loopback)
        || !matches!(mode >> 5, 0 | 3..=5)
        || ((mode >> 1) & 15) as usize >= MEDIA.len()
    {
        return Err(10);
    }
    let mut input = feed_stdin(size);
    let mut first = vec![0; size.min(8)];
    input.read_exact(&mut first).map_err(|_| 10)?;
    // Images brutes : lues et compressées page par page, sans limite globale de 44 Mo.
    let raster = if first.starts_with(b"PLR0") || first.starts_with(b"PLRM") {
        Some(read_raw_pages(&mut (&first[..]).chain(&mut input), size)?)
    } else {
        if size > max_size { return Err(10); }
        None
    };
    let mut caps = std::collections::BTreeSet::new();
    let raw = fetch_endpoint(ip, ipp_port, Some(&ipp_path), "ipp", loopback).map_err(|_| 10)?;
    probe::parse(&raw, &mut caps).ok_or(10)?;
    let Some(model) = caps.iter().find_map(|s| s.strip_prefix("model=")) else { return Err(10); };
    if let Ok(want) = std::env::var("PRINTLOCAL_MODEL") {
        if !want.is_empty() && model != want { return Err(10); }
    }
    match action {
        "print" if size > 0 => {
            if stopped() { return Err(STOPPED); }
            let has_color_caps = caps.iter().any(|s| s.starts_with("v=color") || s.starts_with("v=monochrome") || s.starts_with("v=auto"));
            let color_mode = if !has_color_caps {
                None
            } else if gray {
                if caps.contains("v=monochrome") { Some("monochrome") }
                else if caps.contains("v=auto-monochrome") { Some("auto-monochrome") }
                else { return Err(10); }
            } else if caps.contains("v=color") {
                Some("color")
            } else if caps.contains("v=auto") {
                Some("auto")
            } else {
                return Err(10);
            };
            let media_idx = ((mode >> 1) & 15) as usize;
            let has_media_caps = caps.iter().any(|s| s.starts_with("media="));
            let has_qual_caps = caps.iter().any(|s| s.starts_with("print-quality-supported="));
            if mode >> 5 != 0 {
                if has_media_caps && !caps.contains(&format!("media={media_idx}")) { return Err(10); }
                if has_qual_caps && !caps.contains(&format!("print-quality-supported={}", mode >> 5)) { return Err(10); }
            }
            let req_sides = std::env::var("PRINTLOCAL_SIDES").unwrap_or_else(|_| "one-sided".into());
            let sides = if matches!(req_sides.as_str(), "two-sided-long-edge" | "two-sided-short-edge")
                && caps.contains(&format!("v={req_sides}"))
            {
                req_sides
            } else {
                "one-sided".into()
            };
            // PDF, PWG et JPEG sont relayés de l'entrée vers l'imprimante par blocs ; seuls les cas qui
            // transforment le document (images brutes, JPEG enveloppé en PDF) gardent des données en mémoire.
            let rest = size - first.len();
            let pages = raster.unwrap_or_default();
            let (mut owned, mut relay, mut tail) = (Vec::<Vec<u8>>::new(), false, None);
            let format = if first.starts_with(b"%PDF-") {
                if !caps.contains("v=application/pdf") { return Err(10); }
                relay = true;
                "application/pdf"
            } else if first.starts_with(b"RaS2") {
                if !caps.contains("v=image/pwg-raster") { return Err(10); }
                relay = true;
                "image/pwg-raster"
            } else if !pages.is_empty() {
                if caps.contains("v=image/pwg-raster") {
                    owned = pwg_headers(&pages, media_idx, mode >> 5, &sides);
                    "image/pwg-raster"
                } else if caps.contains("v=image/urf") {
                    owned = urf_headers(&pages, mode >> 5, &sides);
                    "image/urf"
                } else {
                    return Err(10);
                }
            } else if first.starts_with(&[255, 216]) {
                if caps.contains("v=image/jpeg") {
                    // La fin FF D9 est vérifiée avant l'envoi des deux derniers octets.
                    relay = true;
                    tail = Some([255, 217]);
                    "image/jpeg"
                } else if caps.contains("v=application/pdf") {
                    let mut data = first.clone();
                    data.resize(size, 0);
                    input.read_exact(&mut data[first.len()..]).map_err(|_| 10)?;
                    if !data.ends_with(&[255, 217]) { return Err(10); }
                    owned = vec![jpeg_to_pdf(&data, media_idx)?];
                    "application/pdf"
                } else {
                    return Err(10);
                }
            } else {
                return Err(10);
            };
            let opts = JobOpts {
                port: ipp_port,
                path: &ipp_path,
                format,
                sides: &sides,
                send_media: !has_media_caps || caps.contains(&format!("media={media_idx}")),
                send_quality: !has_qual_caps || caps.contains(&format!("print-quality-supported={}", mode >> 5)),
                color_mode,
            };
            let parts: Vec<&[u8]> = if relay {
                vec![&first[..]]
            } else if !pages.is_empty() {
                raster_parts(&owned, &pages)
            } else {
                vec![&owned[0][..]]
            };
            let streamed = relay.then(|| Streamed { source: &mut input, size: rest, tail });
            let id = submit(ip, &opts, mode, &parts, streamed, loopback)?;
            // Suivi toutes les 2 s. PRINTLOCAL_WAIT : durée maximale en secondes, selon la taille du travail.
            let wait = std::env::var("PRINTLOCAL_WAIT").ok().and_then(|s| s.parse::<u32>().ok()).unwrap_or(360).clamp(30, 3600);
            monitor(|op| send(ip, op, id, &[], mode, &opts, loopback), stopped, || thread::sleep(Duration::from_secs(2)), wait / 2)
        }
        "scan" if size == 0 => {
            caps.clear();
            let escl_caps_path = format!("{}/ScannerCapabilities", escl_base.trim_end_matches('/'));
            probe::parse(&fetch_endpoint(ip, escl_port, Some(&escl_caps_path), "scan", loopback).map_err(|_| 10)?, &mut caps).ok_or(10)?;
            if !caps.contains(&format!("x={dpi}")) || !caps.contains(&format!("y={dpi}")) || !caps.contains("v=image/jpeg") || !caps.contains(if gray { "v=grayscale8" } else { "v=rgb24" }) {
                return Err(10);
            }
            let src = std::env::var("PRINTLOCAL_SCAN_SOURCE").unwrap_or_else(|_| "platen".into());
            let source = match src.as_str() {
                "adf-duplex" if caps.contains("input=adf-duplex") => "adf-duplex",
                "adf" | "adf-duplex" if caps.contains("input=adf") || caps.contains("input=adf-duplex") => "adf",
                _ if caps.contains("input=platen") => "platen",
                _ if caps.contains("input=adf") || caps.contains("input=adf-duplex") => "adf",
                _ => return Err(10),
            };
            let max_w = caps.iter().find_map(|s| s.strip_prefix("maxw=")?.parse::<u32>().ok()).unwrap_or(2480);
            let max_h = caps.iter().find_map(|s| s.strip_prefix("maxh=")?.parse::<u32>().ok()).unwrap_or(3508);
            if stopped() { return Err(STOPPED); }
            scan(ip, escl_port, &escl_base, &settings(dpi, gray, source, max_w, max_h)?, loopback)
        }
        _ => Err(10),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode_packbits_lines(mut data: &[u8], w: usize, h: usize, bpp: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(w * h * bpp);
        let mut y = 0usize;
        while y < h {
            let rep = data[0] as usize + 1;
            data = &data[1..];
            let mut row = Vec::with_capacity(w * bpp);
            while row.len() < w * bpp {
                let c = data[0] as usize;
                data = &data[1..];
                if c < 128 {
                    let count = c + 1;
                    for _ in 0..count { row.extend_from_slice(&data[..bpp]); }
                    data = &data[bpp..];
                } else {
                    let count = 257 - c;
                    row.extend_from_slice(&data[..count * bpp]);
                    data = &data[count * bpp..];
                }
            }
            for _ in 0..rep { out.extend_from_slice(&row); }
            y += rep;
        }
        assert!(data.is_empty());
        out
    }

    #[test]
    fn formats() {
        let ip = Ipv4Addr::new(192, 168, 0, 1);
        for (i, paper) in MEDIA.iter().enumerate() {
            for quality in 3..=5 {
                let opts = JobOpts {
                    port: 631, path: "/ipp/print", format: "image/jpeg", sides: "one-sided",
                    send_media: true, send_quality: true, color_mode: Some("color"),
                };
                let b = ipp(ip, 2, 0, b"JPEG", quality << 5 | (i as u8) << 1, &opts);
                assert!(b.windows(paper.len()).any(|x| x == paper.as_bytes()));
                let mut field = b"\x23\x00\x0dprint-quality\x00\x04\0\0\0".to_vec();
                field.push(quality);
                assert!(b.windows(field.len()).any(|x| x == field));
            }
        }
    }

    #[test]
    fn frame() {
        let ip = Ipv4Addr::new(192, 168, 0, 1);
        let opts = JobOpts {
            port: 631, path: "/ipp/print", format: "image/jpeg", sides: "one-sided",
            send_media: true, send_quality: true, color_mode: Some("monochrome"),
        };
        let b = ipp(ip, 2, 0, b"JPEG", 1, &opts);
        assert!(b.ends_with(b"\x03JPEG"));
        assert!(b.windows(10).any(|s| s == b"monochrome"));
        assert_eq!(&ipp(ip, 8, 42, &[], 0, &opts)[2..4], &[0, 8]);
        let ok = b"\x01\x01\0\0\0\0\0\x01\x01\x02\x21\0\x06job-id\0\x04\0\0\0\x2a\x03";
        assert_eq!(answer(ok, 2), Ok(42));
        for n in 0..ok.len() { assert!(answer(&ok[..n], 2).is_err()); }
    }

    #[test]
    fn lifecycle() {
        let mut states = [5, 5, 9].into_iter();
        assert_eq!(monitor(|_| Ok(states.next().unwrap()), || false, || {}, 180), Ok(()));
        let mut calls = vec![];
        assert_eq!(monitor(|op| { calls.push(op); Ok(7) }, || true, || {}, 180), Err(STOPPED));
        assert_eq!(calls, [8, 9]);
        assert_eq!(monitor(|_| Err(UNCERTAIN), || false, || {}, 180), Err(UNCERTAIN));
        assert_eq!(monitor(|_| Ok(8), || false, || {}, 180), Err(FAILED));
        let mut polls = 0;
        assert_eq!(monitor(|_| { polls += 1; Ok(5) }, || false, || {}, 3), Err(UNCERTAIN));
        assert_eq!(polls, 3);
    }

    #[test]
    fn scan_profile() {
        let s = settings(300, false, "platen", 2480, 3300).unwrap();
        assert!(s.contains("RGB24"));
        assert!(s.contains("<pwg:Height>3300</pwg:Height>"));
        assert!(settings(150, true, "adf-duplex", 2550, 3508).unwrap().contains("<pwg:InputSource>Feeder</pwg:InputSource>"));
        assert!(settings(999, true, "platen", 2480, 3508).is_err());
        let reply = |id: &str| location(std::io::Cursor::new(format!("HTTP/1.1 201 Created\r\nLocation: http://other/eSCL/ScanJobs/{id}\r\n\r\n")), "/eSCL");
        assert_eq!(reply("123").unwrap(), "/eSCL/ScanJobs/123");
        assert!(reply("../admin").is_err());
    }

    #[test]
    fn pwg_raster_and_urf_roundtrip() {
        let pixels = vec![
            10, 20, 30, 10, 20, 30, 40, 50, 60, 70, 80, 90,
            10, 20, 30, 10, 20, 30, 40, 50, 60, 70, 80, 90,
            255, 255, 255, 1, 2, 3, 1, 2, 3, 1, 2, 3,
        ];
        let mut raw = Vec::new();
        raw.extend_from_slice(b"PLR0");
        raw.extend_from_slice(&4u32.to_be_bytes());
        raw.extend_from_slice(&3u32.to_be_bytes());
        raw.extend_from_slice(&300u16.to_be_bytes());
        raw.push(0);
        raw.extend_from_slice(&pixels);
        let pwg = encode_pwg_raster(&raw, 0, 4, "two-sided-long-edge").unwrap();
        assert_eq!(&pwg[..4], b"RaS2");
        assert_eq!(&pwg[4..14], b"PwgRaster\0");
        assert_eq!(u32::from_be_bytes(pwg[4 + 372..4 + 376].try_into().unwrap()), 4);
        assert_eq!(u32::from_be_bytes(pwg[4 + 376..4 + 380].try_into().unwrap()), 3);
        assert_eq!(u32::from_be_bytes(pwg[4 + 400..4 + 404].try_into().unwrap()), 19);
        assert_eq!(decode_packbits_lines(&pwg[4 + 1796..], 4, 3, 3), pixels);

        let urf = encode_urf(&raw, 4, "one-sided").unwrap();
        assert_eq!(&urf[..8], b"UNIRAST\0");
        assert_eq!(decode_packbits_lines(&urf[12 + 32..], 4, 3, 3), pixels);
    }

    #[test]
    fn many_pages_stream_beyond_old_limit() {
        // 10 pages A4 à 200 ppp en couleur : 116 Mo bruts, au-delà de l'ancienne limite de 44 Mo.
        let (w, h) = (1653u32, 2339u32);
        let page_len = (w * h * 3) as usize;
        let mut head = b"PLRM".to_vec();
        head.extend(10u16.to_be_bytes());
        let mut stream: Vec<u8> = head.clone();
        for _ in 0..10 {
            stream.extend(b"PLR0");
            stream.extend(w.to_be_bytes());
            stream.extend(h.to_be_bytes());
            stream.extend(200u16.to_be_bytes());
            stream.push(0);
            stream.resize(stream.len() + page_len, 255);
        }
        assert!(stream.len() > 44 * 1024 * 1024);
        let pages = read_raw_pages(&mut &stream[..], stream.len()).unwrap();
        assert_eq!(pages.len(), 10);
        let pwg = encode_pages_pwg(&pages, 0, 4, "two-sided-short-edge");
        assert!(pwg.len() < 1024 * 1024);
        assert_eq!(u32::from_be_bytes(pwg[4 + 368..4 + 372].try_into().unwrap()), 1);
        // Taille annoncée incohérente ou page tronquée : refus.
        assert!(read_raw_pages(&mut &stream[..], stream.len() + 1).is_err());
        assert!(read_raw_pages(&mut &stream[..stream.len() - 1], stream.len() - 1).is_err());
    }

    #[test]
    fn relay_holds_back_the_tail() {
        let jpeg: Vec<u8> = [&[255u8, 216][..], &vec![7u8; 40000], &[255, 217]].concat();
        let mut sent = Vec::new();
        copy_body(&mut &jpeg[..], &mut sent, jpeg.len(), Some([255, 217])).unwrap();
        assert_eq!(sent, jpeg);
        // Fin altérée : tout part sauf les deux derniers octets, l'envoi reste donc incomplet.
        let mut bad = jpeg.clone();
        *bad.last_mut().unwrap() = 0;
        let mut sent = Vec::new();
        assert_eq!(copy_body(&mut &bad[..], &mut sent, bad.len(), Some([255, 217])), Err(14));
        assert_eq!(sent.len(), bad.len() - 2);
        // Flux plus court que prévu : résultat incertain, jamais un succès.
        let mut sent = Vec::new();
        assert_eq!(copy_body(&mut &jpeg[..100], &mut sent, jpeg.len(), None), Err(UNCERTAIN));
        assert_eq!(copy_body(&mut &jpeg[..1], &mut Vec::new(), 1, Some([255, 217])), Err(14));
    }

    #[test]
    fn scan_stream_guard() {
        let mut ok = Jpeg::new();
        for block in [&[255u8][..], &[216, 1, 2][..], &[3, 255][..], &[217][..]] { assert!(ok.feed(block)); }
        assert!(ok.complete());
        let mut bad = Jpeg::new();
        assert!(bad.feed(&[255]));
        assert!(!bad.feed(&[0, 0]));
        let mut open_ended = Jpeg::new();
        assert!(open_ended.feed(&[255, 216, 1, 2, 3]));
        assert!(!open_ended.complete());
        assert!(!Jpeg::new().complete());
    }

    #[test]
    fn stdin_feed_is_chunked_and_ordered() {
        let (tx, rx) = sync_channel::<Vec<u8>>(4);
        thread::spawn(move || { for i in 0..10u8 { tx.send(vec![i; 5]).unwrap(); } });
        let mut feed = Feed { rx, cur: Vec::new(), pos: 0 };
        let mut all = Vec::new();
        feed.read_to_end(&mut all).unwrap();
        assert_eq!(all.len(), 50);
        assert!(all.chunks(5).enumerate().all(|(i, c)| c.iter().all(|&b| b == i as u8)));
    }

    #[test]
    fn jpeg_pdf_wrapper() {
        // Minimal SOF0 JPEG header + EOI
        let fake_jpeg = [0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x11, 8, 0x01, 0x00, 0x02, 0x00, 3, 1, 0x11, 0, 2, 0x11, 1, 3, 0x11, 1, 0xFF, 0xD9];
        let pdf = jpeg_to_pdf(&fake_jpeg, 0).unwrap();
        assert!(pdf.starts_with(b"%PDF-1.4\n"));
        assert!(pdf.windows(16).any(|w| w == b"/Filter /DCTDecode" || w.starts_with(b"/Filter /DCTDeco")));
        assert!(pdf.ends_with(b"%%EOF\n"));
    }
}

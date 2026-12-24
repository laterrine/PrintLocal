//! Transport HTTP restreint pour IPP et eSCL (sans suivi de redirection).
use std::io::{self, Read, Write, BufRead, BufReader};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::Duration;

fn invalid() -> io::Error { io::ErrorKind::InvalidData.into() }

pub fn valid_path(path: &str) -> bool {
    path.starts_with('/')
        && path.len() <= 256
        && !path.bytes().any(|b| b <= 32 || b >= 127 || b == b'?' || b == b'#')
}

pub fn valid_host(ip: Ipv4Addr, port: u16, allow_loopback: bool) -> bool {
    ip.is_private() || (allow_loopback && ip.is_loopback() && port >= 1024)
}

pub fn line(input: &mut impl BufRead) -> io::Result<String> {
    let mut s = String::new();
    input.take(4097).read_line(&mut s)?;
    if s.len()>4096 || !s.ends_with("\r\n") { return Err(invalid()); }
    s.truncate(s.len()-2);
    Ok(s)
}

fn response(input: impl BufRead) -> io::Result<Vec<u8>> {
    framed(input,262144)
}

pub fn framed(input: impl BufRead, limit:usize) -> io::Result<Vec<u8>> {
    let mut body=Vec::new();
    framed_stream(input,limit,|block| { body.extend_from_slice(block); Ok(()) })?;
    Ok(body)
}

/// Même cadrage que `framed`, mais le corps est remis par blocs de 16 Kio à `sink` :
/// la mémoire utilisée ne dépend plus de la taille de la réponse.
pub fn framed_stream(mut input: impl BufRead, limit:usize, mut sink: impl FnMut(&[u8]) -> io::Result<()>) -> io::Result<()> {
    let status = line(&mut input)?;
    if !matches!(status.split_whitespace().take(2).collect::<Vec<_>>().as_slice(),
                 ["HTTP/1.1" | "HTTP/1.0", "200"]) { return Err(invalid()); }
    let mut remaining = 16384usize;
    let (mut chunked, mut length) = (false, None);
    loop {
        let header = line(&mut input)?;
        remaining = remaining.checked_sub(header.len()+2).ok_or_else(invalid)?;
        if header.is_empty() { break; }
        let (key,value) = header.split_once(':').ok_or_else(invalid)?;
        match key.to_ascii_lowercase().as_str() {
            "transfer-encoding" => {
                if chunked || !value.trim().eq_ignore_ascii_case("chunked") { return Err(invalid()); }
                chunked=true;
            }
            "content-length" => {
                if length.is_some() { return Err(invalid()); }
                length=Some(value.trim().parse::<usize>().map_err(|_| invalid())?);
            }
            _ => {}
        }
    }
    if chunked == length.is_some() { return Err(invalid()); }
    let (mut total, mut block)=(0usize,[0u8;16384]);
    for _ in 0..(limit/256).max(1024) {
        let n=match length {
            Some(n)=>n,
            None=>usize::from_str_radix(&line(&mut input)?,16).map_err(|_|invalid())?
        };
        if n>limit-total { return Err(invalid()); }
        let mut left=n;
        while left>0 {
            let k=left.min(block.len());
            input.read_exact(&mut block[..k])?;
            sink(&block[..k])?;
            left-=k;
        }
        total+=n;
        if chunked && !line(&mut input)?.is_empty() { return Err(invalid()); }
        if n==0 || !chunked { return Ok(()); }
    }
    Err(invalid())
}

pub fn attribute(out: &mut Vec<u8>, tag:u8, name:&str, value:&str) {
    out.push(tag);
    for s in [name,value] {
        out.extend((s.len() as u16).to_be_bytes());
        out.extend(s.as_bytes());
    }
}

pub fn printer_uri(ip: Ipv4Addr, port: u16, path: &str) -> String {
    if port == 631 && path == "/ipp/print" {
        format!("ipp://{ip}/ipp/print")
    } else {
        format!("ipp://{ip}:{port}{path}")
    }
}

fn attributes_at(ip: Ipv4Addr, port: u16, path: &str) -> Vec<u8> {
    let mut b=vec![1,1,0,11,0,0,0,1,1];
    attribute(&mut b,71,"attributes-charset","utf-8");
    attribute(&mut b,72,"attributes-natural-language","en");
    attribute(&mut b,69,"printer-uri",&printer_uri(ip, port, path));
    let mut key="requested-attributes";
    for name in [
        "printer-make-and-model",
        "printer-firmware-string-version",
        "document-format-supported",
        "print-color-mode-supported",
        "sides-supported",
        "printer-state",
        "printer-state-reasons",
        "queued-job-count",
        "media-supported",
        "print-quality-supported",
        "marker-names",
        "marker-levels",
        "marker-colors",
        "marker-types",
        "printer-uuid",
    ] {
        attribute(&mut b,68,key,name);
        key="";
    }
    b.push(3);
    b
}

pub fn fetch_endpoint(ip: Ipv4Addr, port: u16, custom_path: Option<&str>, service: &str, allow_loopback: bool) -> io::Result<Vec<u8>> {
    let (default_port, method, default_path, is_ipp) = match service {
        "ipp" => (631u16, "POST", "/ipp/print", true),
        "scan" => (80u16, "GET", "/eSCL/ScannerCapabilities", false),
        "cal" => (80u16, "GET", "/Calibration/State", false),
        "ink" => (80u16, "GET", "/DevMgmt/ConsumableConfigDyn.xml", false),
        _ => return Err(invalid()),
    };
    let port = if port == 0 { default_port } else { port };
    let path = custom_path.filter(|p| !p.is_empty()).unwrap_or(default_path);
    if !valid_host(ip, port, allow_loopback) || !valid_path(path) {
        return Err(invalid());
    }
    let body = if is_ipp { attributes_at(ip, port, path) } else { vec![] };
    let timeout=Duration::from_secs(5);
    let mut tcp=TcpStream::connect_timeout(&SocketAddr::from((ip,port)),timeout)?;
    tcp.set_read_timeout(Some(timeout))?;
    tcp.set_write_timeout(Some(timeout))?;
    write!(tcp,"{method} {path} HTTP/1.1\r\nHost: {ip}:{port}\r\nConnection: close\r\n")?;
    if is_ipp {
        write!(tcp,"Content-Type: application/ipp\r\nContent-Length: {}\r\n",body.len())?;
    }
    tcp.write_all(b"\r\n")?;
    tcp.write_all(&body)?;
    response(BufReader::new(tcp))
}

pub fn fetch(ip:Ipv4Addr, service:&str) -> io::Result<Vec<u8>> {
    fetch_endpoint(ip, 0, None, service, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn read_only() {
        let b=attributes_at(Ipv4Addr::new(192,168,1,1), 631, "/ipp/print");
        assert_eq!(&b[..9], &[1,1,0,11,0,0,0,1,1]);
        assert_eq!(b.last(),Some(&3));
        assert!(fetch(Ipv4Addr::LOCALHOST,"ipp").is_err());
        assert!(valid_host(Ipv4Addr::LOCALHOST, 60000, true));
        assert!(!valid_host(Ipv4Addr::LOCALHOST, 631, true));
        assert!(!valid_path("/ipp/print\r\nEvil: 1"));
    }
    #[test]
    fn fragmented() {
        assert_eq!(response(&b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n1\r\na\r\n2\r\nbc\r\n0\r\n\r\n"[..]).unwrap(), b"abc");
        assert_eq!(response(&b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nabc"[..]).unwrap(), b"abc");
    }
    #[test]
    fn streamed_in_blocks() {
        // Un morceau de 40 000 octets arrive en plusieurs blocs, sans jamais dépasser 16 Kio.
        let mut wire=b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
        wire.extend(b"1\r\nx\r\n9c40\r\n");
        wire.extend(vec![b'y';40000]);
        wire.extend(b"\r\n0\r\n\r\n");
        let (mut seen,mut biggest)=(0usize,0usize);
        framed_stream(&wire[..],1<<20,|b| { seen+=b.len(); biggest=biggest.max(b.len()); Ok(()) }).unwrap();
        assert_eq!((seen,biggest),(40001,16384));
        assert_eq!(framed(&wire[..],1<<20).unwrap().len(),40001);
        assert!(framed_stream(&wire[..],40000,|_| Ok(())).is_err());
        assert!(framed_stream(&wire[..wire.len()-20],1<<20,|_| Ok(())).is_err());
        assert!(framed_stream(&b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nabc"[..],8,|_| Err(invalid())).is_err());
    }
    #[test]
    fn reject() {
        for s in ["302 Found\r\nContent-Length: 0\r\n\r\n","200 OK\r\nContent-Length: 262145\r\n\r\n",
                  "200 OK\r\nContent-Length: 2\r\n\r\na","200 OK\r\nTransfer-Encoding: chunked\r\nContent-Length: 0\r\n\r\n",
                  "200 OK\r\nTransfer-Encoding: chunked\r\n\r\nffffffffffffffff\r\n"] {
            assert!(response(format!("HTTP/1.1 {s}").as_bytes()).is_err());
        }
    }
}

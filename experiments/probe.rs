pub mod transport;
#[cfg(unix)]
use std::io::{Read,Write};
use std::collections::BTreeSet;

/// Formats de papier proposés, dans l'ordre des menus. Source unique côté Rust ;
/// tests/test_coherence.py vérifie les autres copies (Objective-C, HTML, Python).
pub const MEDIA: [&str; 15] = [
    "iso_a4_210x297mm", "iso_a5_148x210mm", "na_letter_8.5x11in", "iso_a6_105x148mm",
    "iso_a3_297x420mm", "na_legal_8.5x14in", "na_executive_7.25x10.5in", "jis_b5_182x257mm",
    "na_index-4x6_4x6in", "na_5x7_5x7in", "na_govt-letter_8x10in", "jpn_hagaki_100x148mm",
    "iso_dl_110x220mm", "iso_c6_114x162mm", "na_number-10_4.125x9.5in",
];

fn record(out:&mut BTreeSet<String>, key:&str, val:&str) {
    let val=val.trim();
    let val_lower=val.to_ascii_lowercase();
    let allowed=match key {
        "document-format-supported" | "DocumentFormat" | "DocumentFormatExt" =>
            matches!(val_lower.as_str(),"image/jpeg"|"image/urf"|"image/pwg-raster"|"application/pclm"|"application/pdf"|"image/png"),
        "sides-supported"=>matches!(val_lower.as_str(),"one-sided"|"two-sided-long-edge"|"two-sided-short-edge"),
        "print-color-mode-supported"=>matches!(val_lower.as_str(),"color"|"monochrome"|"auto"|"auto-monochrome"),
        "ColorMode"=>matches!(val,"RGB24"|"Grayscale8"|"BlackAndWhite1"),
        "XResolution"|"YResolution"=>matches!(val,"75"|"100"|"150"|"200"|"300"|"600"|"1200"|"2400"),
        _=>false
    };
    if allowed {
        let prefix=match key {"XResolution"=>"x","YResolution"=>"y",_=>"v"};
        out.insert(format!("{prefix}={val_lower}"));
    }
}

fn clean_label(bytes:&[u8])->Option<String>{
    let s=std::str::from_utf8(bytes).ok()?.trim();
    if s.is_empty() || s.len()>80 || s.chars().any(|c|c.is_control()||matches!(c,'|'|','|'<'|'>')){return None;}
    Some(s.to_string())
}

fn clean_token(bytes:&[u8])->String{
    let Ok(s)=std::str::from_utf8(bytes) else{return String::new()};
    s.trim().chars().filter(|&c|!c.is_control()&&!matches!(c,'|'|','|'<'|'>'|':'|';'|'=')).take(48).collect()
}

/// Identifiant stable de l'imprimante (RFC 4122), réduit à sa forme canonique.
/// Ne sert qu'à la reconnaissance : l'hôte le remplace par une empreinte avant l'interface.
pub fn clean_uuid(bytes:&[u8])->Option<String>{
    let s=std::str::from_utf8(bytes).ok()?.trim().to_ascii_lowercase();
    let s=s.strip_prefix("urn:uuid:").unwrap_or(&s);
    let hex=s.chars().filter(|c|*c!='-').count();
    if hex!=32 || s.len()>36 || !s.chars().all(|c|c.is_ascii_hexdigit()||c=='-') { return None; }
    Some(s.to_string())
}

fn field<'a>(data: &mut &'a [u8]) -> Option<&'a [u8]> {
    let n = u16::from_be_bytes(data.get(..2)?.try_into().ok()?) as usize;
    let value = data.get(2..2+n)?;
    *data = &data[2+n..];
    Some(value)
}

fn parse_escl(xml: &str, out: &mut BTreeSet<String>) -> Option<&'static str> {
    if xml.contains("<!DOCTYPE") { return None; }
    let doc = roxmltree::Document::parse(xml).ok()?;
    let root = doc.root_element();
    let ns = "http://schemas.hp.com/imaging/escl/2011/05/03";
    let pwg = "http://www.pwg.org/schemas/2010/12/sm";
    if !root.has_tag_name((ns, "ScannerCapabilities")) { return None; }
    let has_platen = root.children().any(|n| n.has_tag_name((ns, "Platen")));
    let has_adf = root.children().any(|n| n.has_tag_name((ns, "Adf")));
    if !has_platen && !has_adf { return None; }
    if has_platen { out.insert("input=platen".into()); }
    if has_adf {
        let duplex = root.descendants().any(|n| n.has_tag_name((ns, "AdfDuplexInputCaps")));
        out.insert(if duplex { "input=adf-duplex".into() } else { "input=adf".into() });
    }
    let mut max_w: Option<u32> = None;
    let mut max_h: Option<u32> = None;
    for node in root.descendants().filter(|n| n.is_element()) {
        let tag = node.tag_name();
        if tag.namespace() == Some(ns) || node.has_tag_name((pwg, "DocumentFormat")) {
            let name = tag.name();
            let txt = node.text().unwrap_or("").trim();
            record(out, name, txt);
            if name == "MaxWidth" {
                if let Ok(v) = txt.parse::<u32>() {
                    if (300..=100000).contains(&v) { max_w = Some(max_w.map_or(v, |m| m.max(v))); }
                }
            } else if name == "MaxHeight" {
                if let Ok(v) = txt.parse::<u32>() {
                    if (300..=100000).contains(&v) { max_h = Some(max_h.map_or(v, |m| m.max(v))); }
                }
            }
        }
    }
    if let Some(w) = max_w { out.insert(format!("maxw={w}")); }
    if let Some(h) = max_h { out.insert(format!("maxh={h}")); }
    Some(if has_platen { "platen" } else { "adf" })
}

pub fn parse(mut data: &[u8], out:&mut BTreeSet<String>) -> Option<&'static str> {
    if data.len() > 262144 { return None; }
    if data.starts_with(b"<") {
        let xml = std::str::from_utf8(data).ok()?;
        return parse_escl(xml, out);
    }
    if data.len() < 9 || data[0] != 1 || data[1] != 1 || data[2] != 0 || !matches!(data[3], 0 | 1) || data[4..9] != [0,0,0,1,1] {
        return None;
    }
    data = &data[9..];
    let (mut printer, mut format) = (false, false);
    let (mut has_jpeg, mut has_pdf, mut has_raster) = (false, false, false);
    let mut key="";
    let mut m_names: Vec<String> = Vec::new();
    let mut m_levels: Vec<i32> = Vec::new();
    let mut m_colors: Vec<String> = Vec::new();
    let mut m_types: Vec<String> = Vec::new();

    while let Some((&tag, rest)) = data.split_first() {
        data = rest;
        match tag {
            3 => {
                if !data.is_empty() || (!has_jpeg && !has_pdf && !has_raster) { return None; }
                let count = m_levels.len().max(m_names.len());
                for i in 0..count.min(16) {
                    let lvl = m_levels.get(i).copied().unwrap_or(-1);
                    let pct = if (0..=100).contains(&lvl) {
                        lvl.to_string()
                    } else if lvl == -3 {
                        "ok".into()
                    } else if lvl == -2 {
                        "-".into()
                    } else {
                        "?".into()
                    };
                    let name = m_names.get(i).cloned().unwrap_or_else(|| format!("Cartouche {}", i + 1));
                    let color = m_colors.get(i).cloned().unwrap_or_default();
                    let kind = m_types.get(i).cloned().unwrap_or_default();
                    out.insert(format!("supply={i:02}:{pct}:{color}:{kind}:{name}"));
                }
                return Some(if has_jpeg { "jpeg" } else if has_pdf { "pdf" } else { "raster" });
            }
            4 => { printer=true; format=false; key=""; }
            0..=15 => return None,
            _ => {
                let name = field(&mut data)?;
                if !name.is_empty() { key=std::str::from_utf8(name).ok()?; format = name==b"document-format-supported"; }
                let value = field(&mut data)?;
                if printer && key=="printer-make-and-model" {
                    if let Some(m)=clean_label(value) { out.insert(format!("model={m}")); }
                }
                if printer && key=="printer-uuid" && tag==69 {
                    if let Some(id)=clean_uuid(value) { out.insert(format!("uuid={id}")); }
                }
                if printer && key=="printer-firmware-string-version" {
                    if let Some(fw)=clean_label(value) { out.insert(format!("fw={fw}")); }
                }
                if printer && (tag==33 || tag==35) && value.len()==4 {
                    let n=i32::from_be_bytes(value.try_into().ok()?);
                    match key {
                        "queued-job-count" | "printer-state" | "print-quality-supported" if n >= 0 => {out.insert(format!("{key}={n}"));},
                        "marker-levels" => { m_levels.push(n); }
                        _=>()
                    }
                }
                if printer && matches!(tag, 53|65|66|68) {
                    match key {
                        "marker-names" => m_names.push(clean_token(value)),
                        "marker-colors" => m_colors.push(clean_token(value).to_ascii_lowercase()),
                        "marker-types" => m_types.push(clean_token(value).to_ascii_lowercase()),
                        _ => {}
                    }
                }
                if printer && key=="printer-state-reasons" {
                    for reason in ["media-empty","media-low","media-jam","media-needed","cover-open","door-open","marker-supply-empty","marker-supply-low","paused","input-tray-missing","none"]{
                        if value.starts_with(reason.as_bytes()){out.insert(format!("alert={reason}"));}
                    }
                }
                if printer && key=="media-supported"{
                    for (n,v) in MEDIA.iter().enumerate(){
                        if value==v.as_bytes(){out.insert(format!("media={n}"));}
                    }
                }
                if printer && matches!(tag,68|73) {
                    record(out,key,std::str::from_utf8(value).ok()?);
                }
                if printer && format && tag==73 {
                    let fmt=std::str::from_utf8(value).unwrap_or("").trim().to_ascii_lowercase();
                    match fmt.as_str() {
                        "image/jpeg" => has_jpeg = true,
                        "application/pdf" => has_pdf = true,
                        "image/pwg-raster" | "image/urf" | "application/pclm" => has_raster = true,
                        _ => {}
                    }
                }
            }
        }
    }
    None
}

#[allow(dead_code)]
#[cfg(unix)]
fn main() {
    let arg=std::env::args().nth(1).unwrap();
    let mut input=Vec::new();
    if arg=="--live" {
        // The parent receives the response only via a private socket on fd 0.
        use std::os::unix::net::UnixStream;
        use std::os::fd::AsFd;
        let mut channel=UnixStream::from(std::os::fd::OwnedFd::from(std::io::stdin().as_fd().try_clone_to_owned().unwrap()));
        let mut target=[0u8;5];
        channel.read_exact(&mut target).unwrap();
        let ip=std::net::Ipv4Addr::new(target[0],target[1],target[2],target[3]);
        let service=match target[4] {0=>"ipp",1=>"scan",_=>std::process::exit(2)};
        input=transport::fetch(ip,service).unwrap_or_else(|_|std::process::exit(3));
        channel.write_all(&input).unwrap();
    } else if arg=="-" {
        std::io::stdin().take(262145).read_to_end(&mut input).unwrap();
    } else {
        input=std::fs::read(&arg).unwrap();
    }
    let mut values=BTreeSet::new();
    let label=parse(&input,&mut values).unwrap_or("unknown");
    values.retain(|v| v.starts_with("v=")||v.starts_with("x=")||v.starts_with("y="));
    println!("{label}");
    if label!="unknown" && (arg=="--live" || arg=="-") {
        for v in values { println!("{v}"); }
    }
}

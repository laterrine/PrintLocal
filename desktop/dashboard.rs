//! Lecture de l'état : impression, numérisation et niveaux, par requêtes en lecture seule.
use std::{collections::BTreeSet, net::Ipv4Addr};
use probe::{parse, transport::{fetch_endpoint, valid_host}};

fn env_u16(key: &str, default: u16) -> u16 {
    std::env::var(key).ok().and_then(|s| s.parse().ok()).filter(|&p| p > 0).unwrap_or(default)
}

fn env_path(key: &str, default: &str) -> String {
    std::env::var(key).ok().filter(|s| s.starts_with('/')).unwrap_or_else(|| default.to_string())
}

fn allow_loopback() -> bool {
    std::env::var("PRINTLOCAL_ALLOW_LOOPBACK").as_deref() == Ok("1")
}

/// Lecture allégée : état et encre seulement. Les capacités du scanner et le
/// calibrage changent rarement et sont repris de la dernière lecture complète.
fn light() -> bool {
    std::env::var("PRINTLOCAL_LIGHT").as_deref() == Ok("1")
}

fn inks(data: &[u8]) -> [Option<u8>; 2] {
    let mut result = [None, None];
    let Ok(text) = std::str::from_utf8(data) else { return result };
    if text.contains("<!DOCTYPE") { return result }
    let Ok(doc) = roxmltree::Document::parse(text) else { return result };
    for label in doc.descendants().filter(|n| n.tag_name().name() == "ConsumableLabelCode") {
        let i = match label.text() { Some("K") => 0, Some("CMY") => 1, _ => continue };
        if let Some(parent) = label.parent() {
            result[i] = parent.children().find(|n| n.tag_name().name() == "ConsumablePercentageLevelRemaining")
                .and_then(|n| n.text()?.trim().parse().ok()).filter(|v| *v <= 100);
        }
    }
    result
}

fn legacy_ink_pair(print: &BTreeSet<String>) -> [Option<u8>; 2] {
    let mut k = None;
    let mut c = None;
    for item in print {
        let Some(rest) = item.strip_prefix("supply=") else { continue };
        let mut parts = rest.splitn(5, ':');
        let (_idx, pct_s, color, _kind, name) = (
            parts.next().unwrap_or(""),
            parts.next().unwrap_or(""),
            parts.next().unwrap_or(""),
            parts.next().unwrap_or(""),
            parts.next().unwrap_or(""),
        );
        let Ok(pct) = pct_s.parse::<u8>() else { continue };
        if pct > 100 { continue; }
        let lname = name.to_ascii_lowercase();
        let lcolor = color.to_ascii_lowercase();
        if k.is_none() && (lcolor == "#000000" || lcolor == "black" || lname.contains("black") || lname.contains("noir") || lname == "k") {
            k = Some(pct);
        } else if c.is_none() && (lname.contains("tricolor") || lname.contains("tri-color") || lname == "cmy" || lcolor == "tricolor") {
            c = Some(pct);
        }
    }
    [k, c]
}

/// Lit l'état d'une imprimante désignée : `ok|capacités d'impression|capacités de numérisation|encre K|encre couleur|ip`,
/// ou `profile` si le modèle diffère de celui attendu. `None` : imprimante injoignable ou réponse invalide.
pub fn read(ip: Ipv4Addr, expected: Option<String>) -> Option<String> {
    let ipp_port = env_u16("PRINTLOCAL_IPP_PORT", 631);
    let ipp_path = env_path("PRINTLOCAL_IPP_PATH", "/ipp/print");
    let escl_port = env_u16("PRINTLOCAL_ESCL_PORT", 80);
    let escl_base = env_path("PRINTLOCAL_ESCL_PATH", "/eSCL");
    let escl_caps = format!("{}/ScannerCapabilities", escl_base.trim_end_matches('/'));
    let loopback = allow_loopback();
    if !valid_host(ip, ipp_port, loopback) { return None; }
    let mut print = BTreeSet::new();
    let ipp_bytes = fetch_endpoint(ip, ipp_port, Some(&ipp_path), "ipp", loopback).ok()?;
    parse(&ipp_bytes, &mut print)?;
    let Some(model) = print.iter().find_map(|s| s.strip_prefix("model=").map(str::to_string)) else {
        return Some("profile".into());
    };
    if let Some(want) = expected {
        if model != want { return Some("profile".into()); }
    }
    let has_numeric_supply = print.iter().any(|s| {
        s.strip_prefix("supply=")
            .and_then(|r| r.split(':').nth(1))
            .and_then(|p| p.parse::<u8>().ok())
            .is_some_and(|v| v <= 100)
    });
    let is_hp = model.to_ascii_lowercase().contains("hp");
    let ink_handle = if !ip.is_loopback() && (!has_numeric_supply || is_hp) {
        Some(std::thread::spawn(move || fetch_endpoint(ip, 0, None, "ink", false).map(|v| inks(&v)).unwrap_or_default()))
    } else {
        None
    };
    let light = light();
    let mut scan = BTreeSet::new();
    if !light && valid_host(ip, escl_port, loopback) {
        if fetch_endpoint(ip, escl_port, Some(&escl_caps), "scan", loopback)
            .ok()
            .and_then(|bytes| parse(&bytes, &mut scan))
            .is_none()
        {
            scan.clear();
        }
    }
    let mut pair = legacy_ink_pair(&print);
    if let Some(handle) = ink_handle {
        if let Ok(ledm) = handle.join() {
            if !has_numeric_supply && (ledm[0].is_some() || ledm[1].is_some()) {
                print.retain(|s| !s.starts_with("supply="));
                pair = ledm;
            } else {
                if pair[0].is_none() { pair[0] = ledm[0]; }
                if pair[1].is_none() { pair[1] = ledm[1]; }
            }
        }
    }
    let [k, c] = pair.map(|n| n.map(|v| v.to_string()).unwrap_or_default());
    if !light && is_hp && !ip.is_loopback() {
        if let Ok(data) = fetch_endpoint(ip, 0, None, "cal", false) {
            if let Ok(s) = std::str::from_utf8(&data) {
                if s.contains(">CalibrationRequired<") { print.insert("align".into()); }
            }
        }
    }
    let join = |s: BTreeSet<String>| s.into_iter().collect::<Vec<_>>().join(",");
    Some(format!("ok|{}|{}|{k}|{c}|{ip}", join(print), join(scan)))
}

#[test]
fn uuid_sanitization() {
    use probe::clean_uuid;
    assert_eq!(clean_uuid(b"6D4FF0CE-6B11-11D8-8020-000000000000").as_deref(), Some("6d4ff0ce-6b11-11d8-8020-000000000000"));
    assert_eq!(clean_uuid(b"urn:uuid:bad|value"), None);
    assert_eq!(clean_uuid(b"urn:uuid:1234"), None);
    assert_eq!(clean_uuid(b"6d4ff0ce6b1111d88020000000000000").as_deref(), Some("6d4ff0ce6b1111d88020000000000000"));
}

#[test]
fn levels() {
    let xml = b"<Config><Item><ConsumableLabelCode>CMY</ConsumableLabelCode><ConsumablePercentageLevelRemaining>0</ConsumablePercentageLevelRemaining></Item><Item><ConsumableLabelCode>K</ConsumableLabelCode><ConsumablePercentageLevelRemaining>101</ConsumablePercentageLevelRemaining></Item></Config>";
    assert_eq!(inks(xml), [None, Some(0)]);
    assert_eq!(inks(b"<bad"), [None, None]);
}

#[test]
fn model_sanitization() {
    let mut header = vec![1, 1, 0, 0, 0, 0, 0, 1, 1, 4];
    let mut add = |tag: u8, k: &[u8], v: &[u8]| {
        header.push(tag);
        header.extend((k.len() as u16).to_be_bytes());
        header.extend(k);
        header.extend((v.len() as u16).to_be_bytes());
        header.extend(v);
    };
    add(65, b"printer-make-and-model", b"Any Printer 123");
    add(65, b"printer-firmware-string-version", b"FW|bad");
    add(69, b"printer-uuid", b"urn:uuid:0A1B2C3D-0000-1000-8000-00AABBCCDDEE");
    add(73, b"document-format-supported", b"image/jpeg");
    header.push(3);
    let mut out = BTreeSet::new();
    assert_eq!(parse(&header, &mut out), Some("jpeg"));
    assert!(out.contains("model=Any Printer 123"));
    assert!(out.contains("uuid=0a1b2c3d-0000-1000-8000-00aabbccddee"));
    assert!(!out.iter().any(|s| s.starts_with("fw=")));
}

#[test]
fn universal_ipp_pdf_raster_and_supplies() {
    let mut pkt = vec![1, 1, 0, 1, 0, 0, 0, 1, 1, 4];
    let mut add = |tag: u8, k: &[u8], v: &[u8]| {
        pkt.push(tag);
        pkt.extend((k.len() as u16).to_be_bytes());
        pkt.extend(k);
        pkt.extend((v.len() as u16).to_be_bytes());
        pkt.extend(v);
    };
    add(65, b"printer-make-and-model", b"Brother MFC-L3770CDW");
    add(73, b"document-format-supported", b"application/pdf");
    add(73, b"", b"image/pwg-raster");
    add(68, b"sides-supported", b"two-sided-long-edge");
    add(65, b"marker-names", b"Black Toner");
    add(65, b"", b"Cyan Toner");
    add(33, b"marker-levels", &80i32.to_be_bytes());
    add(33, b"", &(-3i32).to_be_bytes());
    add(68, b"marker-colors", b"#000000");
    add(68, b"", b"#00FFFF");
    add(68, b"marker-types", b"toner");
    add(68, b"", b"toner");
    pkt.push(3);
    let mut out = BTreeSet::new();
    assert_eq!(parse(&pkt, &mut out), Some("pdf"));
    assert!(out.contains("v=application/pdf"));
    assert!(out.contains("v=image/pwg-raster"));
    assert!(out.contains("v=two-sided-long-edge"));
    assert!(out.contains("supply=00:80:#000000:toner:Black Toner"));
    assert!(out.contains("supply=01:ok:#00ffff:toner:Cyan Toner"));
    assert_eq!(legacy_ink_pair(&out), [Some(80), None]);
}

#[test]
fn escl_adf_and_bounds() {
    let xml = br#"<ScannerCapabilities xmlns="http://schemas.hp.com/imaging/escl/2011/05/03"><Adf><AdfSimplexInputCaps><MaxWidth>2550</MaxWidth><MaxHeight>3300</MaxHeight></AdfSimplexInputCaps><ColorMode>RGB24</ColorMode><XResolution>150</XResolution><YResolution>150</YResolution><DocumentFormatExt>image/jpeg</DocumentFormatExt></Adf></ScannerCapabilities>"#;
    let mut out = BTreeSet::new();
    assert_eq!(parse(xml, &mut out), Some("adf"));
    assert!(out.contains("input=adf"));
    assert!(out.contains("maxw=2550"));
    assert!(out.contains("maxh=3300"));
    assert!(out.contains("x=150"));
}

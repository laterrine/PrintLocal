//! PrintLocal Lite : état, impression et numérisation en ligne de commande.
//!
//! Ni fenêtre, ni WebView, ni Python : un seul exécutable statique d'environ 0,5 Mo pour les machines
//! modestes (32 bits, ARMv7, vieux PC). Le moteur est celui de l'application (`desktop/jobs.rs` et
//! `desktop/dashboard.rs`) ; les travaux d'impression et de numérisation sont confiés à une copie de ce
//! programme lancée en sous-processus (`--reader`), seule à écrire sur le réseau, comme le Reader de l'application.
//!
//! Cible toujours désignée par l'utilisateur (adresse IPv4 privée) : aucune découverte, aucun envoi automatique.
#[path = "../desktop/dashboard.rs"]
mod dashboard;
#[path = "../desktop/jobs.rs"]
mod jobs;

use probe::transport::valid_host;
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::process::{ChildStdin, Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

const VERSION: &str = "0.7";
const USAGE: &str = "PrintLocal Lite : imprimer et numériser sur votre réseau local, sans interface graphique.

Usage :
  printlocal etat <ip> [--modele NOM]
  printlocal imprimer <ip> <fichier.pdf|fichier.jpg> [options]
  printlocal numeriser <ip> <sortie.jpg> [options]
  printlocal aide | version

Impression :
  --noir-blanc               noir et blanc (couleur par défaut)
  --qualite 3|4|5            brouillon, normale, haute (défaut : celle de l'imprimante)
  --papier FORMAT            a4 (défaut), a5, a6, a3, letter, legal, executive, b5, photo-10x15,
                             photo-13x18, photo-20x25, hagaki, dl, c6, n10 ou un rang de 0 à 14
  --recto-verso long|court   recto verso automatique si l'imprimante le propose
  --attente SECONDES         durée maximale de suivi du travail (30 à 3600, défaut 360)
Numérisation :
  --dpi 75|100|150|200|300|600   résolution (défaut 300)
  --noir-blanc               niveaux de gris
  --chargeur                 chargeur automatique (ADF) ; --chargeur-recto-verso pour les deux faces
  --ecraser                  remplacer le fichier de sortie s'il existe
Commun :
  --modele NOM               refuse tout appareil dont le modèle annoncé diffère (voir `printlocal etat`)

L'adresse doit être une adresse IPv4 privée (10.x, 172.16-31.x, 192.168.x) que vous désignez vous-même.
Ctrl+C annule proprement le travail en cours. Codes de sortie : 0 réussi, 2 usage, 3 imprimante injoignable,
4 autre modèle, 10 refusé avant envoi, 11 résultat incertain, 12 annulé, 13 échec signalé, 14 document invalide.
";

const PAPERS: [&str; 15] = [
    "a4", "a5", "letter", "a6", "a3", "legal", "executive", "b5",
    "photo-10x15", "photo-13x18", "photo-20x25", "hagaki", "dl", "c6", "n10",
];
const MAX_DOCUMENT: u64 = 44 * 1024 * 1024;

/// Options de la ligne de commande : arguments positionnels, options avec valeur, interrupteurs.
#[derive(Default, Debug)]
struct Args {
    positional: Vec<String>,
    values: BTreeMap<String, String>,
    switches: Vec<String>,
}

fn parse_args(raw: &[String], valued: &[&str], switches: &[&str]) -> Result<Args, String> {
    let mut args = Args::default();
    let mut it = raw.iter();
    while let Some(arg) = it.next() {
        match arg.strip_prefix("--") {
            None => args.positional.push(arg.clone()),
            Some(name) if valued.contains(&name) => {
                let value = it.next().ok_or_else(|| format!("--{name} attend une valeur."))?;
                if args.values.insert(name.to_string(), value.clone()).is_some() {
                    return Err(format!("--{name} est donné deux fois."));
                }
            }
            Some(name) if switches.contains(&name) => args.switches.push(name.to_string()),
            Some(name) => return Err(format!("Option inconnue : --{name}")),
        }
    }
    Ok(args)
}

impl Args {
    fn has(&self, name: &str) -> bool { self.switches.iter().any(|s| s == name) }
    fn value(&self, name: &str) -> Option<&str> { self.values.get(name).map(String::as_str) }
}

fn parse_target(text: &str) -> Result<Ipv4Addr, String> {
    let ip: Ipv4Addr = text.parse().map_err(|_| format!("« {text} » n'est pas une adresse IPv4."))?;
    if !valid_host(ip, 631, false) {
        return Err("Adresse refusée : seules les adresses privées (10.x, 172.16-31.x, 192.168.x) sont acceptées.".into());
    }
    Ok(ip)
}

fn paper_index(text: &str) -> Result<u8, String> {
    if let Some(i) = PAPERS.iter().position(|p| p.eq_ignore_ascii_case(text)) { return Ok(i as u8); }
    match text.parse::<u8>() {
        Ok(n) if (n as usize) < PAPERS.len() => Ok(n),
        _ => Err(format!("Format de papier inconnu : {text}")),
    }
}

/// Octet de mode du protocole du lecteur : noir et blanc (bit 0), papier (bits 1-4), qualité (bits 5-7).
fn pack_mode(gray: bool, paper: u8, quality: u8) -> u8 {
    u8::from(gray) | (paper & 15) << 1 | quality << 5
}

// ---------------------------------------------------------------------------------------------
// Interruption (Ctrl+C) : sans bibliothèque externe, par les appels système directs.
// ---------------------------------------------------------------------------------------------

static INTERRUPTS: AtomicUsize = AtomicUsize::new(0);

#[cfg(unix)]
mod signals {
    use std::sync::atomic::Ordering;
    extern "C" {
        fn signal(signal: i32, handler: extern "C" fn(i32)) -> usize;
    }
    extern "C" fn on_signal(_: i32) {
        super::INTERRUPTS.fetch_add(1, Ordering::SeqCst);
    }
    pub fn install() {
        // SIGINT = 2 et SIGTERM = 15 sur Linux comme sur macOS.
        unsafe {
            signal(2, on_signal);
            signal(15, on_signal);
        }
    }
}

#[cfg(windows)]
mod signals {
    use std::sync::atomic::Ordering;
    #[link(name = "kernel32")]
    extern "system" {
        fn SetConsoleCtrlHandler(handler: Option<unsafe extern "system" fn(u32) -> i32>, add: i32) -> i32;
    }
    unsafe extern "system" fn on_ctrl(_: u32) -> i32 {
        super::INTERRUPTS.fetch_add(1, Ordering::SeqCst);
        1
    }
    pub fn install() {
        unsafe { SetConsoleCtrlHandler(Some(on_ctrl), 1); }
    }
}

// ---------------------------------------------------------------------------------------------
// Lancement du lecteur
// ---------------------------------------------------------------------------------------------

/// Travail confié au lecteur : ce que décrit l'en-tête de 11 octets (adresse, mode, résolution, taille).
struct Job<'a> {
    action: &'a str,
    ip: Ipv4Addr,
    mode: u8,
    dpi: u16,
    size: u32,
    env: Vec<(&'a str, String)>,
}

/// Exécute le travail et rend le code de sortie du lecteur (0 : réussi). `body` : document à imprimer ;
/// `output` : fichier qui reçoit l'image numérisée (valable uniquement si le code est 0).
fn run_reader(job: &Job, body: Option<File>, output: Option<File>) -> i32 {
    let Ok(exe) = std::env::current_exe() else { return 10 };
    let mut command = Command::new(exe);
    command.args(["--reader", job.action]).stdin(Stdio::piped()).stderr(Stdio::null());
    command.stdout(if output.is_some() { Stdio::piped() } else { Stdio::null() });
    for (key, value) in &job.env { command.env(key, value); }
    // Ctrl+C ne doit atteindre que ce programme : c'est lui qui demande au lecteur d'annuler proprement.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0000_0200);
    let Ok(mut child) = command.spawn() else { return 10 };

    let mut header = Vec::with_capacity(11);
    header.extend(job.ip.octets());
    header.push(job.mode);
    header.extend(job.dpi.to_be_bytes());
    header.extend(job.size.to_be_bytes());
    let mut stdin = child.stdin.take().expect("entrée du lecteur");
    let size = u64::from(job.size);
    let (give_back, held_rx) = mpsc::channel::<ChildStdin>();
    // Le document est copié par blocs ; l'entrée reste ouverte ensuite, car l'octet « x » qu'on y écrit annule le travail.
    let feeder = thread::spawn(move || {
        if stdin.write_all(&header).is_err() { return; }
        if let Some(file) = body {
            if io::copy(&mut file.take(size), &mut stdin).unwrap_or(0) != size { return; }
        }
        let _ = stdin.flush();
        let _ = give_back.send(stdin);
    });
    let drain = output.map(|mut out| {
        let mut pipe = child.stdout.take().expect("sortie du lecteur");
        thread::spawn(move || io::copy(&mut pipe, &mut out).and_then(|_| out.flush()).is_ok())
    });

    let (mut held, mut cancelled) = (None::<ChildStdin>, false);
    let status = loop {
        if let Ok(pipe) = held_rx.try_recv() { held = Some(pipe); }
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {}
            Err(_) => break None,
        }
        let interrupts = INTERRUPTS.load(Ordering::SeqCst);
        if interrupts >= 2 {
            let _ = child.kill();
        } else if interrupts == 1 && !cancelled {
            cancelled = true;
            match held.as_mut() {
                Some(pipe) => { let _ = pipe.write_all(b"x").and_then(|_| pipe.flush()); }
                // Envoi du document non terminé : rien n'est encore parti vers l'imprimante.
                None => { let _ = child.kill(); }
            }
        }
        thread::sleep(Duration::from_millis(100));
    };
    drop(held);
    let _ = feeder.join();
    let copied = drain.map_or(true, |handle| handle.join().unwrap_or(false));
    match status {
        Some(status) => match status.code() {
            Some(0) if !copied => 11,
            Some(code) => code,
            None if cancelled => 12,
            None => 11,
        },
        None => 11,
    }
}

fn explain(code: i32) -> &'static str {
    match code {
        10 => "Refusé avant tout envoi : adresse, modèle, format de document ou option non pris en charge par cet appareil. Rien n'a été transmis.",
        11 => "Résultat incertain : l'imprimante a pu recevoir ou terminer le travail. Vérifiez l'appareil avant de recommencer.",
        12 => "Travail annulé.",
        13 => "L'imprimante a signalé un échec.",
        14 => "Document invalide ou tronqué (PDF ou JPEG attendu).",
        _ => "Arrêt inattendu du lecteur.",
    }
}

fn child_env(args: &Args) -> Vec<(&'static str, String)> {
    let mut env = Vec::new();
    if let Some(model) = args.value("modele") { env.push(("PRINTLOCAL_MODEL", model.to_string())); }
    env
}

// ---------------------------------------------------------------------------------------------
// Commandes
// ---------------------------------------------------------------------------------------------

fn print_document(args: &Args) -> Result<i32, String> {
    let [ip, path] = args.positional.as_slice() else { return Err("Usage : printlocal imprimer <ip> <fichier>".into()) };
    let ip = parse_target(ip)?;
    let paper = paper_index(args.value("papier").unwrap_or("a4"))?;
    let quality = match args.value("qualite") {
        None => 0,
        Some(q @ ("3" | "4" | "5")) => q.parse().unwrap(),
        Some(q) => return Err(format!("Qualité inconnue : {q} (3, 4 ou 5).")),
    };
    let mut env = child_env(args);
    match args.value("recto-verso") {
        None => {}
        Some("long") => env.push(("PRINTLOCAL_SIDES", "two-sided-long-edge".into())),
        Some("court") => env.push(("PRINTLOCAL_SIDES", "two-sided-short-edge".into())),
        Some(other) => return Err(format!("Recto verso inconnu : {other} (long ou court).")),
    }
    if let Some(wait) = args.value("attente") {
        wait.parse::<u32>().map_err(|_| "--attente attend un nombre de secondes.".to_string())?;
        env.push(("PRINTLOCAL_WAIT", wait.to_string()));
    }
    let file = File::open(path).map_err(|_| format!("Impossible d'ouvrir {path}."))?;
    let length = file.metadata().map_err(|_| format!("Impossible de lire {path}."))?.len();
    if length == 0 || length > MAX_DOCUMENT {
        return Err(format!("Document refusé : {path} doit peser entre 1 octet et 44 Mio."));
    }
    let job = Job { action: "print", ip, mode: pack_mode(args.has("noir-blanc"), paper, quality), dpi: 300, size: length as u32, env };
    println!("Envoi de {path} vers {ip}…");
    let code = run_reader(&job, Some(file), None);
    println!("{}", if code == 0 { "Impression terminée." } else { explain(code) });
    Ok(code)
}

fn scan_document(args: &Args) -> Result<i32, String> {
    let [ip, path] = args.positional.as_slice() else { return Err("Usage : printlocal numeriser <ip> <sortie.jpg>".into()) };
    let ip = parse_target(ip)?;
    let dpi: u16 = match args.value("dpi").unwrap_or("300") {
        d @ ("75" | "100" | "150" | "200" | "300" | "600") => d.parse().unwrap(),
        d => return Err(format!("Résolution inconnue : {d} (75, 100, 150, 200, 300 ou 600).")),
    };
    let mut env = child_env(args);
    if args.has("chargeur-recto-verso") {
        env.push(("PRINTLOCAL_SCAN_SOURCE", "adf-duplex".into()));
    } else if args.has("chargeur") {
        env.push(("PRINTLOCAL_SCAN_SOURCE", "adf".into()));
    }
    let target = PathBuf::from(path);
    if target.exists() && !args.has("ecraser") {
        return Err(format!("{path} existe déjà (ajoutez --ecraser pour le remplacer)."));
    }
    // L'image est écrite dans un fichier temporaire voisin, validé seulement si le lecteur réussit.
    let mut partial = target.clone().into_os_string();
    partial.push(".part");
    let partial = PathBuf::from(partial);
    let out = OpenOptions::new().write(true).create_new(true).open(&partial)
        .map_err(|_| format!("Impossible de créer {} (déjà présent ou dossier inaccessible).", partial.display()))?;
    let job = Job { action: "scan", ip, mode: u8::from(args.has("noir-blanc")), dpi, size: 0, env };
    println!("Numérisation depuis {ip} à {dpi} ppp…");
    let code = run_reader(&job, None, Some(out));
    if code == 0 && fs::metadata(&partial).map_or(false, |m| m.len() > 4) {
        if target.exists() { let _ = fs::remove_file(&target); }
        fs::rename(&partial, &target).map_err(|_| format!("Impossible d'écrire {path}."))?;
        println!("Image enregistrée : {path}");
        return Ok(0);
    }
    let _ = fs::remove_file(&partial);
    let code = if code == 0 { 11 } else { code };
    println!("{}", explain(code));
    Ok(code)
}

fn status(args: &Args) -> Result<i32, String> {
    let [ip_text] = args.positional.as_slice() else { return Err("Usage : printlocal etat <ip> [--modele NOM]".into()) };
    let ip = parse_target(ip_text)?;
    let expected = args.value("modele").map(str::to_string).filter(|m| !m.is_empty());
    match dashboard::read(ip, expected) {
        None => { println!("Imprimante injoignable à l'adresse {ip}."); Ok(3) }
        Some(line) if line == "profile" => { println!("L'appareil à {ip} n'est pas le modèle attendu."); Ok(4) }
        Some(line) => { print!("{}", describe(&line)); Ok(0) }
    }
}

/// Met en forme la ligne `ok|capacités d'impression|capacités de numérisation|encre K|encre couleur|ip`.
fn describe(line: &str) -> String {
    let mut fields = line.split('|');
    if fields.next() != Some("ok") { return "Réponse inattendue.\n".into(); }
    let (print, scan) = (fields.next().unwrap_or(""), fields.next().unwrap_or(""));
    let (black, color, ip) = (fields.next().unwrap_or(""), fields.next().unwrap_or(""), fields.next().unwrap_or(""));
    let items: Vec<&str> = print.split(',').filter(|s| !s.is_empty()).collect();
    let find = |key: &str| items.iter().find_map(|s| s.strip_prefix(key));
    let mut out = String::new();
    out += &format!("Imprimante : {} ({ip})\n", find("model=").unwrap_or("modèle inconnu"));
    if let Some(fw) = find("fw=") { out += &format!("Micrologiciel : {fw}\n"); }
    let state = match find("printer-state=") {
        Some("3") => "prête",
        Some("4") => "impression en cours",
        Some("5") => "arrêtée",
        _ => "inconnu",
    };
    out += &format!("État : {state}");
    if let Some(n) = find("queued-job-count=") { out += &format!(", {n} travail(aux) en attente"); }
    out += "\n";
    for reason in items.iter().filter_map(|s| s.strip_prefix("alert=")) {
        let text = match reason {
            "media-empty" => "plus de papier",
            "media-low" => "papier bas",
            "media-jam" => "bourrage papier",
            "media-needed" => "papier requis",
            "cover-open" => "capot ouvert",
            "door-open" => "porte ouverte",
            "marker-supply-empty" => "consommable vide",
            "marker-supply-low" => "consommable bas",
            "paused" => "en pause",
            "input-tray-missing" => "bac absent",
            _ => continue,
        };
        out += &format!("Alerte : {text}\n");
    }
    let supplies: Vec<&str> = items.iter().filter_map(|s| s.strip_prefix("supply=")).collect();
    for supply in &supplies {
        let mut p = supply.splitn(5, ':');
        let (_, level, _, _, name) = (p.next(), p.next().unwrap_or("?"), p.next(), p.next(), p.next().unwrap_or("Consommable"));
        match level.parse::<u8>() {
            Ok(n) => out += &format!("Niveau {name} : {n} %\n"),
            Err(_) => out += &format!("Niveau {name} : non communiqué\n"),
        }
    }
    if supplies.is_empty() {
        if !black.is_empty() { out += &format!("Encre noire : {black} %\n"); }
        if !color.is_empty() { out += &format!("Encre couleur : {color} %\n"); }
    }
    let values = |set: &[&str]| -> Vec<String> {
        items.iter().filter_map(|s| s.strip_prefix("v=")).filter(|v| set.contains(v)).map(str::to_string).collect()
    };
    let formats: Vec<&str> = items.iter().filter_map(|s| s.strip_prefix("v=")).filter_map(|v| match v {
        "application/pdf" => Some("PDF"),
        "image/jpeg" => Some("JPEG"),
        "image/pwg-raster" => Some("PWG Raster"),
        "image/urf" => Some("URF"),
        "application/pclm" => Some("PCLm"),
        "image/png" => Some("PNG"),
        _ => None,
    }).collect();
    out += &format!("Formats acceptés : {}\n", if formats.is_empty() { "non annoncés".into() } else { formats.join(", ") });
    let colors = values(&["color", "monochrome", "auto", "auto-monochrome"]);
    if !colors.is_empty() { out += &format!("Modes couleur : {}\n", colors.join(", ")); }
    let duplex = values(&["two-sided-long-edge", "two-sided-short-edge"]);
    out += &format!("Recto verso automatique : {}\n", if duplex.is_empty() { "non".to_string() } else { duplex.join(", ") });
    let papers: Vec<&str> = items.iter().filter_map(|s| s.strip_prefix("media=")?.parse::<usize>().ok()).filter_map(|n| PAPERS.get(n).copied()).collect();
    if !papers.is_empty() { out += &format!("Papiers : {}\n", papers.join(", ")); }
    let scan_items: Vec<&str> = scan.split(',').filter(|s| !s.is_empty()).collect();
    if scan_items.is_empty() {
        out += "Numérisation : non annoncée\n";
    } else {
        let sources: Vec<&str> = scan_items.iter().filter_map(|s| match s.strip_prefix("input=")? {
            "platen" => Some("vitre"),
            "adf" => Some("chargeur"),
            "adf-duplex" => Some("chargeur recto verso"),
            _ => None,
        }).collect();
        let mut dpis: Vec<u32> = scan_items.iter().filter_map(|s| s.strip_prefix("x=")?.parse().ok()).collect();
        dpis.sort_unstable();
        out += &format!("Numérisation : {} ; {} ppp\n", sources.join(", "), dpis.iter().map(u32::to_string).collect::<Vec<_>>().join(", "));
    }
    out
}

fn run(raw: &[String]) -> Result<i32, String> {
    let Some(command) = raw.first() else { print!("{USAGE}"); return Ok(2) };
    let rest = &raw[1..];
    match command.as_str() {
        "aide" | "help" | "--help" | "-h" => { print!("{USAGE}"); Ok(0) }
        "version" | "--version" => { println!("PrintLocal Lite {VERSION}"); Ok(0) }
        "etat" | "status" => status(&parse_args(rest, &["modele"], &[])?),
        "imprimer" | "print" => print_document(&parse_args(rest, &["modele", "qualite", "papier", "recto-verso", "attente"], &["noir-blanc"])?),
        "numeriser" | "scan" => scan_document(&parse_args(rest, &["modele", "dpi"], &["noir-blanc", "chargeur", "chargeur-recto-verso", "ecraser"])?),
        other => Err(format!("Commande inconnue : {other} (voir `printlocal aide`).")),
    }
}

fn main() -> ExitCode {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    // Mode interne : le lecteur réseau (protocole de l'application sur l'entrée standard).
    if raw.first().map(String::as_str) == Some("--reader") {
        let code = raw.get(1).map_or(10, |action| jobs::run(action).err().unwrap_or(0));
        std::process::exit(code);
    }
    signals::install();
    match run(&raw) {
        Ok(code) => ExitCode::from(code as u8),
        Err(message) => {
            eprintln!("{message}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(parts: &[&str]) -> Vec<String> { parts.iter().map(|s| s.to_string()).collect() }

    #[test]
    fn paper_names_follow_the_engine_order() {
        let tokens = [
            "iso_a4", "iso_a5", "na_letter", "iso_a6", "iso_a3", "na_legal", "na_executive", "jis_b5",
            "na_index-4x6", "na_5x7", "na_govt-letter", "jpn_hagaki", "iso_dl", "iso_c6", "na_number-10",
        ];
        for (i, token) in tokens.iter().enumerate() {
            assert!(probe::MEDIA[i].starts_with(token), "{i}");
            assert_eq!(paper_index(PAPERS[i]), Ok(i as u8));
            assert_eq!(paper_index(&i.to_string()), Ok(i as u8));
        }
        assert!(paper_index("15").is_err() && paper_index("a0").is_err());
    }

    #[test]
    fn mode_byte_matches_the_reader_protocol() {
        assert_eq!(pack_mode(false, 0, 0), 0);
        assert_eq!(pack_mode(true, 0, 0), 1);
        assert_eq!(pack_mode(false, 14, 5), 14 << 1 | 5 << 5);
        assert_eq!(pack_mode(true, 2, 4) & 1, 1);
        assert_eq!(pack_mode(true, 2, 4) >> 5, 4);
        assert_eq!((pack_mode(true, 2, 4) >> 1) & 15, 2);
    }

    #[test]
    fn arguments_are_strict() {
        let a = parse_args(&strings(&["192.168.0.5", "f.pdf", "--qualite", "4", "--noir-blanc"]), &["qualite"], &["noir-blanc"]).unwrap();
        assert_eq!(a.positional, ["192.168.0.5", "f.pdf"]);
        assert_eq!((a.value("qualite"), a.has("noir-blanc")), (Some("4"), true));
        assert!(parse_args(&strings(&["--inconnue"]), &[], &[]).is_err());
        assert!(parse_args(&strings(&["--qualite"]), &["qualite"], &[]).is_err());
        assert!(parse_args(&strings(&["--qualite", "3", "--qualite", "4"]), &["qualite"], &[]).is_err());
    }

    #[test]
    fn only_private_targets() {
        assert!(parse_target("192.168.1.20").is_ok() && parse_target("10.0.0.2").is_ok() && parse_target("172.20.1.1").is_ok());
        for bad in ["8.8.8.8", "127.0.0.1", "169.254.1.1", "printer.local", "192.168.1", "172.32.0.1"] {
            assert!(parse_target(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn status_is_readable() {
        let line = "ok|alert=media-low,fw=TJP1FN1845AR,model=HP DeskJet 2600 series,printer-state=3,queued-job-count=0,supply=00:80:#000000:ink:Black,v=application/pdf,v=color,v=image/jpeg,v=two-sided-long-edge,media=0,media=2|input=platen,x=150,x=300|80|55|192.168.0.9";
        let text = describe(line);
        for expected in [
            "Imprimante : HP DeskJet 2600 series (192.168.0.9)", "Micrologiciel : TJP1FN1845AR", "État : prête, 0 travail(aux) en attente",
            "Alerte : papier bas", "Niveau Black : 80 %", "Formats acceptés : PDF, JPEG", "Modes couleur : color",
            "Recto verso automatique : two-sided-long-edge", "Papiers : a4, letter", "Numérisation : vitre ; 150, 300 ppp",
        ] {
            assert!(text.contains(expected), "{expected}\n{text}");
        }
        assert!(describe("ok||||").contains("Numérisation : non annoncée"));
        assert!(describe("offline").contains("inattendue"));
        // Sans ligne de consommable détaillée, les deux niveaux hérités sont affichés.
        assert!(describe("ok|model=X||60|40|10.0.0.1").contains("Encre couleur : 40 %"));
    }
}

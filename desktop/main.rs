mod dashboard;
mod jobs;

fn main() {
    if let Some(command) = std::env::args().nth(1) {
        if command == "dashboard" {
            let ip = std::env::args().nth(2).and_then(|s| s.parse().ok());
            let expected = std::env::args().nth(3).filter(|s| !s.is_empty());
            println!("{}", ip.and_then(|ip| dashboard::read(ip, expected)).unwrap_or_else(|| "offline".into()));
            return;
        }
        if let Err(code) = jobs::run(&command) { std::process::exit(code) }
        return;
    }
    std::process::exit(10)
}

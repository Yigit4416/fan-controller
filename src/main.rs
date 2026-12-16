mod awcc;
mod background;
mod cli;
mod controller;
mod curve;
mod hwinfo;
mod live;
mod replies;
mod settings;
mod smm;
mod tui;
fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let preview = matches!(
        args.first().map(String::as_str),
        Some("--preview" | "preview")
    );
    let cmd = args.first().map(String::as_str).unwrap_or("");
    if matches!(cmd, "__curve-worker" | "start" | "stop" | "curve-status") {
        let result = match cmd {
            "__curve-worker" => controller::worker(),
            "start" => background::launch().and_then(|_| show_status()),
            "stop" => background::stop().map(|message| println!("{message}")),
            _ => show_status(),
        };
        if let Err(e) = result {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    } else if cmd == "awcc" {
        if let Err(e) = awcc::run(&args[1..]) {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    } else if args.is_empty() || preview || cmd == "--monitor" {
        if let Err(e) = tui::start(preview, args.is_empty()) {
            eprintln!("error: {e}");
        }
    } else {
        cli::execute(args);
    }
}
fn show_status() -> Result<(), String> {
    let state = background::status()?;
    println!(
        "{} (background AWCC controller, requested state)",
        state.label()
    );
    if matches!(
        state,
        background::Status::Running(_) | background::Status::Failsafe
    ) {
        if let Some(s) = live::Snapshot::read() {
            println!(
                "Active {} in {}\n{}\nAWCC + optional HWiNFO | poll {} s | up {} s | down {} s\n{}",
                s.profile(),
                s.folder,
                s.temperatures(),
                s.prefs.control,
                s.prefs.rise,
                s.prefs.cooldown,
                s.curve.summary()
            );
            println!("{}", s.thresholds());
            if s.rejected {
                println!("Reload rejected. Previous configuration retained.");
            }
        } else {
            println!("Worker details unavailable or stale. Older workers require a restart.");
        }
    }
    Ok(())
}

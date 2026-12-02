use redpoint::machine::Machine;
use redpoint::report;
use redpoint::services::Services;
use redpoint::sys::Root;
use std::time::Duration;

mod ui;

const HELP: &str = "redpoint: every ThinkPad hardware setting in one window

Usage: redpoint [--dump | --watch] [--root DIR]

  (nothing)   Open the window
  --dump      Print what this laptop has and reads now
  --watch     The same, every 2 seconds
  --root DIR  Read a fake machine from DIR instead of /
  --snapshot FILE.png [--section NAME] [--search TEXT] [--size WxH] [--at MS] [--set KEY=VALUE]...
              Draw the window into a picture without opening it
  --version   Print the version
";

fn main() {
    let mut args = std::env::args().skip(1);
    let (mut text, mut watch, mut root) = (false, false, Root::system());
    let mut shot: Option<ui::Shot> = None;
    let need = |args: &mut dyn Iterator<Item = String>, what: &str| {
        args.next().unwrap_or_else(|| fail(&format!("{what} needs a value")))
    };
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--dump" => text = true,
            "--watch" => (text, watch) = (true, true),
            "--root" => match args.next() {
                Some(dir) => root = Root::new(dir),
                None => fail("--root needs a folder"),
            },
            "--snapshot" => {
                let path = need(&mut args, "--snapshot");
                let prefs = String::new();
                shot = Some(ui::Shot { path, size: (820, 640), section: None, search: None, at_ms: 1500, prefs });
            }
            "--section" | "--search" | "--size" | "--at" | "--set" => {
                let value = need(&mut args, &arg);
                let Some(s) = shot.as_mut() else { fail(&format!("{arg} goes after --snapshot")) };
                match arg.as_str() {
                    "--section" => s.section = Some(value),
                    "--search" => s.search = Some(value),
                    "--at" => s.at_ms = value.parse().unwrap_or_else(|_| fail("--at needs milliseconds")),
                    "--set" => s.prefs += &format!("{value}\n"),
                    _ => {
                        let (w, h) = value.split_once('x').unwrap_or_else(|| fail("--size is like 820x640"));
                        s.size = (w.parse().unwrap_or(820), h.parse().unwrap_or(640));
                    }
                }
            }
            // For making assets/icon.png from the same shapes as the window icon.
            "--write-icon" => {
                let path = need(&mut args, "--write-icon");
                return ui::write_icon(&path, 256).unwrap_or_else(|e| fail(&e.to_string()));
            }
            "--version" => return println!("redpoint {}", env!("CARGO_PKG_VERSION")),
            "-h" | "--help" => return print!("{HELP}"),
            other => fail(&format!("unknown option {other}")),
        }
    }
    if let Some(shot) = shot {
        if let Err(e) = ui::snapshot(root, shot) {
            fail(&e);
        }
        return;
    }
    if !text {
        if let Err(e) = ui::run(root) {
            fail(&e);
        }
        return;
    }
    let services = Services::system(&root);
    loop {
        let text = report::text(&Machine::read(&root), &services);
        if !watch {
            return print!("{text}");
        }
        print!("\x1b[H\x1b[2J{text}");
        std::thread::sleep(Duration::from_secs(2));
    }
}

fn fail(msg: &str) -> ! {
    eprintln!("redpoint: {msg}\n\n{HELP}");
    std::process::exit(2);
}

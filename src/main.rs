#![deny(unsafe_code)]
mod device;
mod monitor;
mod protocol;
mod ui;
use anyhow::{Result, bail};

fn main() -> Result<()> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    match args.first().map(String::as_str) {
        _ if args.len() > 1 => bail!("Укажите один параметр. См. --help"),
        Some("--diagnose") => {
            let s = device::scan(true)?;
            println!(
                "Keychron Desktop {}\n{}",
                env!("CARGO_PKG_VERSION"),
                s.interfaces.join("\n")
            );
            if s.interfaces.is_empty() {
                println!("USB HID Keychron не обнаружены")
            }
            for u in [s.mouse, s.board].into_iter().flatten() {
                println!(
                    "{:?} · {} · {:?}",
                    u.target,
                    u.target.transport(),
                    u.reading
                );
            }
            for msg in s.notes {
                println!("{msg}")
            }
        }
        Some("-h" | "--help") => println!(
            "keychron-desktop [--tray | --diagnose | --version]\n  --tray      Запуск в трее\n  --diagnose  Проверить USB HID и прочитать состояние без изменения настроек"
        ),
        Some("--version") => println!("Keychron Desktop {}", env!("CARGO_PKG_VERSION")),
        Some("--smoke-test") => ui::run(false, true)?,
        Some("--tray") => ui::run(true, false)?,
        None => ui::run(false, false)?,
        _ => bail!("Неизвестный параметр. См. --help"),
    }
    Ok(())
}

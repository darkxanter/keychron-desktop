use crate::protocol::{Charge, Power};
use anyhow::{Result, ensure};
use std::{fs, path::PathBuf};
pub const DEFAULT: u8 = 20;
fn path() -> Result<PathBuf> {
    let home = std::env::home_dir().ok_or_else(|| anyhow::anyhow!("Нет домашнего каталога"))?;
    #[cfg(target_os = "macos")]
    let dir = home.join("Library/Application Support");
    #[cfg(not(target_os = "macos"))]
    let dir = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".config"));
    Ok(dir.join("keychron-desktop").join("threshold"))
}
pub fn load() -> u8 {
    path()
        .and_then(|p| Ok(fs::read_to_string(p)?))
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .filter(|p| *p <= 100)
        .unwrap_or(DEFAULT)
}
pub fn save(value: u8) -> Result<()> {
    ensure!(value <= 100, "Порог выше 100%");
    let file = path()?;
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?
    }
    let tmp = file.with_extension("tmp");
    fs::write(&tmp, format!("{value}\n"))?;
    fs::rename(tmp, file)?;
    Ok(())
}

#[derive(Default)]
pub struct Alarm {
    sent: bool,
}
impl Alarm {
    pub fn update(&mut self, charge: Option<Charge>, threshold: u8) -> bool {
        if threshold == 0 {
            self.sent = false;
            return false;
        }
        let Some(c) = charge else { return false };
        if c.power != Power::Battery || c.percent >= threshold + 5 {
            self.sent = false;
            return false;
        }
        if c.percent <= threshold && !self.sent {
            self.sent = true;
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hysteresis_and_sleep() {
        let mut a = Alarm::default();
        for (p, alert) in [
            (21, false),
            (20, true),
            (20, false),
            (255, false),
            (19, false),
            (22, false),
            (20, false),
            (25, false),
            (18, true),
        ] {
            assert_eq!(a.update(Charge::decode(p, 0), 20), alert);
        }
    }
    #[test]
    fn charging_and_disabled() {
        let mut a = Alarm::default();
        assert!(!a.update(Charge::decode(0, 0), 0));
        assert!(a.update(Charge::decode(0, 0), 5));
        assert!(!a.update(Charge::decode(1, 1), 5));
        assert!(!a.update(Charge::decode(100, 2), 5));
        assert!(a.update(Charge::decode(4, 0), 5));
    }
}

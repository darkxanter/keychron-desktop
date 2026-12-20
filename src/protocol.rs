//! Report IDs are handled by the transport. All offsets here start at the opcode.
use anyhow::{Result, bail, ensure};

pub const VID: u16 = 0x3434;
pub const M5: u16 = 0xd068;
pub const KEYBOARDS: [u16; 2] = [0x0ea0, 0x0ea1];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Feature,
    Link,
    Keyboard,
}

pub trait Wire {
    fn query(&self, request: &[u8]) -> Result<Vec<u8>>;
    fn set_dpi(&self, packet: &[u8]) -> Result<()>;
    fn pushed_charge(&self) -> Option<Charge> {
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Power {
    Battery,
    Charging,
    Full,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Charge {
    pub percent: u8,
    pub power: Power,
}
impl Charge {
    pub fn decode(percent: u8, state: u8) -> Option<Self> {
        let power = match state {
            0 => Power::Battery,
            1 => Power::Charging,
            2 => Power::Full,
            _ => return None,
        };
        (percent <= 100).then_some(Self { percent, power })
    }
    pub fn label(self) -> String {
        let state = match self.power {
            Power::Battery => "",
            Power::Charging => " · зарядка",
            Power::Full => " · заряжено",
        };
        format!("{}%{state}", self.percent)
    }
    pub fn companion(b: &[u8]) -> Option<Self> {
        match b {
            [0xa4, p, lo, hi, s, 1 | 4, 0 | 1, ..]
                if (2500..=5000).contains(&u16::from_le_bytes([*lo, *hi])) =>
            {
                Self::decode(*p, *s)
            }
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dpi {
    pub values: [u16; 5],
    pub stages: [u8; 3],
    pub count: u8,
    pub mode: usize,
}
impl Dpi {
    fn parse(b: &[u8], mode: usize) -> Option<Self> {
        if b.len() < 18 || mode > 1 {
            return None;
        }
        let count = b[16];
        let stages = [b[2] & 15, b[3] & 15, b[4] & 15];
        let values = std::array::from_fn(|i| u16::from_le_bytes([b[5 + 2 * i], b[6 + 2 * i]]));
        if !(1..=5).contains(&count)
            || stages.iter().any(|&s| s >= count)
            || values[..count as usize]
                .iter()
                .any(|&d| !(50..=12000).contains(&d))
        {
            return None;
        }
        Some(Self {
            values,
            stages,
            count,
            mode,
        })
    }
    pub fn active(self) -> usize {
        self.stages[self.mode] as usize
    }
    fn packet(self) -> [u8; 15] {
        let mut packet = [0; 15];
        packet[0] = 0x40;
        packet[1..4].copy_from_slice(&self.stages);
        for (dst, dpi) in packet[4..14]
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip(self.values)
        {
            dst.copy_from_slice(&dpi.to_le_bytes())
        }
        packet[14] = self.count;
        packet
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Settings {
    Mouse {
        dpi: Option<Dpi>,
    },
    Board {
        brightness: Option<u8>,
        profile: Option<(u8, u8)>,
    },
}
#[derive(Clone, Debug)]
pub struct Reading {
    pub charge: Option<Charge>,
    pub settings: Settings,
}

#[derive(Clone, Copy, Debug)]
pub enum Change {
    Dpi {
        original: Dpi,
        stage: usize,
        value: u16,
    },
    Brightness {
        original: u8,
        value: u8,
    },
    Profile {
        original: u8,
        index: u8,
    },
}

fn paired_mouse(b: &[u8]) -> bool {
    b.starts_with(&[3])
        && b.get(2..).is_some_and(|slots| {
            slots
                .as_chunks::<5>()
                .0
                .iter()
                .take(3)
                .any(|s| *s == [0x34, 0x34, 0x68, 0xd0, 1])
        })
}

pub fn mouse(w: &(impl Wire + ?Sized), role: Role, pid: u16) -> Result<Reading> {
    let link = role == Role::Link;
    let mode = usize::from(pid != M5);
    let identity = if link {
        w.query(&[2, mode as u8])
    } else {
        w.query(&[6])
    };
    let direct_id = identity
        .as_ref()
        .is_ok_and(|b| b.get(3..7) == Some(&[0x34, 0x34, 0x68, 0xd0]));
    if pid != M5 && !direct_id {
        ensure!(
            paired_mouse(&w.query(&[3])?),
            "Нет активной M5 1K. Подвигайте мышью и обновите данные."
        );
    }
    let (charge, dpi) = if link {
        let status = w.query(&[6])?;
        ensure!(status.len() >= 20 && status[0] == 6, "Неполный ответ M5");
        (
            Charge::decode(status[19] & 127, status[19] >> 7),
            Dpi::parse(&status, mode),
        )
    } else {
        let b = identity?;
        ensure!(
            b.len() >= 12 && b[0] == 6 && b[3..5] == [0x34, 0x34],
            "Нет ответа M5 1K"
        );
        (
            Charge::decode(b[10], b[11] & 3),
            w.query(&[7]).ok().and_then(|s| Dpi::parse(&s, mode)),
        )
    };
    Ok(Reading {
        charge,
        settings: Settings::Mouse { dpi },
    })
}

fn is_k10(id: &[u8]) -> bool {
    matches!(id, [0x34, 0x34, 0x0e, 0xa0 | 0xa1])
}
pub fn keyboard(w: &(impl Wire + ?Sized), pid: u16) -> Result<Reading> {
    let wireless = !KEYBOARDS.contains(&pid);
    let version = w.query(&[1]);
    // VIA adds the keyboard's big-endian USB identity on a wireless transport.
    let mut known = !wireless
        || version
            .as_ref()
            .is_ok_and(|v| v.get(3..7).is_some_and(is_k10));
    if !known
        && let Ok(s) = w.query(&[0xb2])
        && s.len() >= 7
        && s[6] == 1
    {
        known = is_k10(&[s[3], s[2], s[5], s[4]]);
    }
    let via = known
        && version
            .as_ref()
            .is_ok_and(|v| matches!(v.as_slice(), [1, 0, 11..=20, ..]));
    let brightness = if via {
        w.query(&[8, 3, 1]).ok().and_then(|v| v.get(3).copied())
    } else {
        None
    };
    let profile = if via {
        w.query(&[0xa9, 0x10])
            .ok()
            .and_then(|v| match v.as_slice() {
                [0xa9, 0x10, cur, n, ..] if *n <= 8 && cur < n => Some((*cur, *n)),
                _ => None,
            })
    } else {
        None
    };
    // Unsupported commands can be echoed. A sentinel keeps that distinct from 0%.
    let mut charge = if known {
        w.query(&[0xa7, 0x31, 0xff, 0xff])
            .ok()
            .and_then(|v| match v.as_slice() {
                [0xa7, 0x31, p, s, ..] => Charge::decode(*p, *s),
                _ => None,
            })
    } else {
        None
    };
    if charge.is_none() {
        charge = if wireless {
            w.pushed_charge()
        } else {
            w.query(&[0xa4]).ok().and_then(|v| Charge::companion(&v))
        };
    }
    ensure!(
        known || charge.is_some(),
        "Приёмник подключён. K10 HE не ответила. Для настройки попробуйте USB в режиме Cable."
    );
    Ok(Reading {
        charge,
        settings: Settings::Board {
            brightness,
            profile,
        },
    })
}

pub fn read(w: &(impl Wire + ?Sized), role: Role, pid: u16) -> Result<Reading> {
    match role {
        Role::Keyboard => keyboard(w, pid),
        _ => mouse(w, role, pid),
    }
}

pub fn apply(w: &(impl Wire + ?Sized), role: Role, pid: u16, change: Change) -> Result<()> {
    let old = read(w, role, pid)?.settings;
    let expected = match (old, change) {
        (
            Settings::Mouse { dpi: Some(mut dpi) },
            Change::Dpi {
                original,
                stage,
                value,
            },
        ) if dpi == original => {
            ensure!(
                stage < usize::from(dpi.count)
                    && (50..=12000).contains(&value)
                    && value.is_multiple_of(50),
                "Недопустимое значение DPI"
            );
            dpi.stages[dpi.mode] = stage as u8;
            dpi.values[stage] = value;
            w.set_dpi(&dpi.packet())?;
            Settings::Mouse { dpi: Some(dpi) }
        }
        (
            Settings::Board {
                brightness: Some(b),
                profile,
            },
            Change::Brightness { original, value },
        ) if original == b => {
            w.query(&[7, 3, 1, value])?;
            ensure!(
                w.query(&[8, 3, 1])?.get(3) == Some(&value),
                "Клавиатура не подтвердила яркость"
            );
            w.query(&[9, 3])?;
            Settings::Board {
                brightness: Some(value),
                profile,
            }
        }
        (
            Settings::Board {
                brightness,
                profile: Some((cur, n)),
            },
            Change::Profile { original, index },
        ) if cur == original && index < n => {
            w.query(&[0xa9, 0x11, index])?;
            Settings::Board {
                brightness,
                profile: Some((index, n)),
            }
        }
        _ => bail!("Устройство или настройки изменились. Обновите данные и повторите."),
    };
    let actual = read(w, role, pid)?.settings;
    let verified = match (expected, actual, change) {
        (
            Settings::Board { brightness: a, .. },
            Settings::Board { brightness: b, .. },
            Change::Brightness { .. },
        ) => a == b,
        (
            Settings::Board { profile: a, .. },
            Settings::Board { profile: b, .. },
            Change::Profile { .. },
        ) => a == b,
        (a, b, _) => a == b,
    };
    ensure!(
        verified,
        "Не удалось подтвердить изменение при повторном чтении"
    );
    Ok(())
}

#[cfg(test)]
#[path = "protocol_tests.rs"]
mod tests;

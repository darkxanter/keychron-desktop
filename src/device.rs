use crate::protocol::{self, Change, Charge, KEYBOARDS, M5, Reading, Role, VID, Wire};
use anyhow::{Context, Result, bail, ensure};
use hidapi::{DeviceInfo, HidApi, HidDevice};
use std::{
    cell::Cell,
    collections::HashSet,
    ffi::CString,
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub path: CString,
    pub pid: u16,
    pub role: Role,
}
impl Target {
    pub fn transport(&self) -> &'static str {
        if KEYBOARDS.contains(&self.pid) || self.pid == M5 {
            "USB"
        } else {
            "2,4 ГГц"
        }
    }
}
#[derive(Clone, Debug)]
pub struct Unit {
    pub target: Target,
    pub reading: Reading,
}

#[derive(Default, Debug)]
pub struct Scan {
    pub mouse: Option<Unit>,
    pub board: Option<Unit>,
    pub notes: Vec<String>,
    pub interfaces: Vec<String>,
}

struct Port {
    dev: HidDevice,
    role: Role,
    pushed: Cell<Option<Charge>>,
}
impl Port {
    fn output(&self, report: u8, size: usize, request: &[u8]) -> Result<()> {
        let mut packet = vec![0; size + 1];
        packet[0] = report;
        packet[1..=request.len()].copy_from_slice(request);
        ensure!(
            self.dev.write(&packet)? == packet.len(),
            "Неполная запись HID"
        );
        Ok(())
    }
    fn receive(&self, ms: u64, mut matches: impl FnMut(&[u8]) -> bool) -> Result<Vec<u8>> {
        let end = Instant::now() + Duration::from_millis(ms);
        let mut buf = [0; 128];
        while Instant::now() < end {
            let wait = end
                .saturating_duration_since(Instant::now())
                .as_millis()
                .max(1);
            let n = self.dev.read_timeout(&mut buf, wait as i32)?;
            if n == 0 {
                break;
            }
            let mut b = &buf[..n];
            if self.role == Role::Keyboard {
                if n == 33 && b[0] == 0 {
                    b = &b[1..]
                }
                if b.len() != 32 {
                    continue;
                }
                if let Some(c) = Charge::companion(b) {
                    self.pushed.set(Some(c));
                }
                ensure!(b[0] != 0xff, "Команда VIA недоступна");
            }
            if matches(b) {
                return Ok(b.to_vec());
            }
        }
        bail!("Нет ответа HID")
    }
    fn feature(&self, request: &[u8]) -> Result<Vec<u8>> {
        let mut packet = [0; 21];
        packet[0] = 0x51;
        packet[1..=request.len()].copy_from_slice(request);
        self.dev.send_feature_report(&packet)?;
        for wait in [200, 100, 200, 250] {
            thread::sleep(Duration::from_millis(wait));
            let mut data = [0; 21];
            data[0] = 0x51;
            let n = self.dev.get_feature_report(&mut data)?;
            if n > 1 && data[0] == 0x51 && (data[1] == request[0] || request[0] == 0x40) {
                return Ok(data[1..n].to_vec());
            }
        }
        bail!("Нет ответа на запрос M5 через 0x51")
    }
}
impl Wire for Port {
    fn query(&self, r: &[u8]) -> Result<Vec<u8>> {
        match self.role {
            Role::Feature => self.feature(r),
            Role::Link => {
                let (id, len) = if r[0] == 6 { (0xb3, 63) } else { (0xb5, 20) };
                self.output(id, len, r)?;
                let b = self.receive(800, |b| b.starts_with(&[id + 1, r[0]]))?;
                Ok(b[1..].to_vec())
            }
            Role::Keyboard => {
                self.output(0, 32, r)?;
                let prefix = match r[0] {
                    7 | 8 => 3,
                    9 | 0xa7 | 0xa9 => 2,
                    _ => 1,
                };
                self.receive(600, |b| b.starts_with(&r[..prefix]))
            }
        }
    }
    fn set_dpi(&self, packet: &[u8]) -> Result<()> {
        match self.role {
            Role::Feature => {
                self.feature(packet)?;
            }
            Role::Link => {
                self.output(0xb5, 20, packet)?;
                let ack = self.receive(900, |b| {
                    matches!(b, [0xb6, 0x40, ..] | [0xb6, 0xe4, _, 0x40, ..])
                })?;
                ensure!(
                    ack[1] != 0xe4 || ack[2] == 0,
                    "Мышь отклонила изменение DPI"
                );
            }
            Role::Keyboard => bail!("Неверный интерфейс"),
        }
        Ok(())
    }
    fn pushed_charge(&self) -> Option<Charge> {
        if self.pushed.get().is_none() {
            let _ = self.receive(2400, |b| Charge::companion(b).is_some());
        }
        self.pushed.get()
    }
}

// Only log matched configuration replies, never arbitrary HID input.
struct LoggingPort<'a>(&'a Port);
impl Wire for LoggingPort<'_> {
    fn query(&self, request: &[u8]) -> Result<Vec<u8>> {
        let result = self.0.query(request);
        match &result {
            Ok(data) => println!("{:?} {:02x?} → {:02x?}", self.0.role, request, data),
            Err(e) => println!("{:?} {:02x?} → {e:#}", self.0.role, request),
        }
        result
    }
    fn set_dpi(&self, _packet: &[u8]) -> Result<()> {
        bail!("Только диагностика")
    }
    fn pushed_charge(&self) -> Option<Charge> {
        self.0.pushed_charge()
    }
}

fn candidate(pid: u16, page: u16, usage: u16) -> bool {
    match (page, usage) {
        (0xff60, 0x61) => {
            KEYBOARDS.contains(&pid) || matches!(pid, 0xd026 | 0xd029 | 0xd030 | 0xd031 | 0xd027)
        }
        (0x8c | 0xffc1, 1) => matches!(
            pid,
            M5 | 0xd026 | 0xd029 | 0xd027 | 0xd028 | 0xd030 | 0xd031
        ),
        _ => false,
    }
}
// Follow HID short item boundaries, so a value embedded in another item
// cannot be mistaken for a report ID.
fn mouse_role(desc: &[u8]) -> Option<Role> {
    let mut b = desc;
    let (mut feature, mut status, mut command) = (false, false, false);
    while let Some(&tag) = b.first() {
        let len = if tag == 0xfe {
            3 + usize::from(*b.get(1)?)
        } else {
            1 + [0, 1, 2, 4][usize::from(tag & 3)]
        };
        if tag == 0x85 {
            match *b.get(1)? {
                0x51 => feature = true,
                0xb3 => status = true,
                0xb5 => command = true,
                _ => {}
            }
        }
        b = b.get(len..)?;
    }
    if status && command {
        Some(Role::Link)
    } else if feature {
        Some(Role::Feature)
    } else {
        None
    }
}

#[cfg(target_os = "macos")]
const ACCESS_HINT: &str =
    "Проверьте подключение и разрешение «Мониторинг ввода» в настройках macOS";
#[cfg(not(target_os = "macos"))]
const ACCESS_HINT: &str = "Проверьте правило udev и подключение";

fn shared_api() -> Result<HidApi> {
    let api = HidApi::new()?;
    #[cfg(target_os = "macos")]
    {
        // Do not take exclusive ownership of a receiver used for system input.
        api.set_open_exclusive(false);
        ensure!(
            !api.get_open_exclusive(),
            "Не удалось включить совместный доступ HID"
        );
    }
    Ok(api)
}

fn open(api: &HidApi, d: &DeviceInfo) -> Result<Option<(Target, Port)>> {
    let pid = d.product_id();
    let dev = d.open_device(api).context(ACCESS_HINT)?;
    let info = dev.get_device_info()?;
    ensure!(
        info.vendor_id() == VID && info.product_id() == pid,
        "Устройство сменилось"
    );
    let role = if d.usage_page() == 0xff60 {
        Role::Keyboard
    } else {
        let mut buf = [0; 4096];
        let n = dev.get_report_descriptor(&mut buf)?;
        let Some(role) = mouse_role(&buf[..n]) else {
            return Ok(None);
        };
        role
    };
    Ok(Some((
        Target {
            pid,
            path: d.path().to_owned(),
            role,
        },
        Port {
            dev,
            role,
            pushed: Cell::new(None),
        },
    )))
}

fn devices(api: &HidApi) -> impl Iterator<Item = &DeviceInfo> {
    api.device_list()
        .filter(|d| d.vendor_id() == VID && matches!(d.bus_type(), hidapi::BusType::Usb))
}
pub fn scan(diagnostics: bool) -> Result<Scan> {
    let api = shared_api()?;
    let mut scan = Scan::default();
    let mut seen = HashSet::new();
    let mut list: Vec<_> = devices(&api).collect();
    list.sort_by_key(|d| {
        (
            !KEYBOARDS.contains(&d.product_id()) && d.product_id() != M5,
            match d.usage_page() {
                0xffc1 => 0,
                0x8c if !matches!(d.product_id(), 0xd030 | 0xd031) => 1,
                0xff60 if matches!(d.product_id(), 0xd030 | 0xd031) => 2,
                _ => 3,
            },
        )
    });
    for d in list {
        let pid = d.product_id();
        let path = d.path().to_string_lossy();
        scan.interfaces.push(format!(
            "{path}  3434:{pid:04x}  {:04x}:{:02x}",
            d.usage_page(),
            d.usage()
        ));
        if !candidate(pid, d.usage_page(), d.usage()) || !seen.insert(d.path()) {
            continue;
        }
        let keyboard = d.usage_page() == 0xff60;
        let slot = if keyboard {
            &mut scan.board
        } else {
            &mut scan.mouse
        };
        if slot.is_some() {
            continue;
        }
        let (target, port) = match open(&api, d) {
            Ok(Some(pair)) => pair,
            Ok(None) => continue,
            Err(e) => {
                scan.notes.push(format!("{path} · {e:#}"));
                continue;
            }
        };
        let log = LoggingPort(&port);
        let wire: &dyn Wire = if diagnostics { &log } else { &port };
        match protocol::read(wire, target.role, pid) {
            Ok(reading) => *slot = Some(Unit { target, reading }),
            Err(e) => scan
                .notes
                .push(format!("{path} · {pid:04x} · {:?} · {e:#}", target.role)),
        }
    }
    Ok(scan)
}

pub fn apply(target: &Target, change: Change) -> Result<()> {
    let api = shared_api()?;
    for d in devices(&api) {
        if d.path() != target.path.as_c_str()
            || d.product_id() != target.pid
            || !candidate(d.product_id(), d.usage_page(), d.usage())
        {
            continue;
        }
        if let Some((actual, port)) = open(&api, d)?
            && actual == *target
        {
            return protocol::apply(&port, target.role, target.pid, change);
        }
    }
    bail!("Устройство отключено или сменило интерфейс")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hid_items() {
        assert_eq!(mouse_role(&[0x06, 0x85, 0x51]), None);
        assert_eq!(mouse_role(&[0x85, 0x51, 0x85, 0x52]), Some(Role::Feature));
        assert_eq!(mouse_role(&[0x85, 0xb3, 0x85, 0xb5]), Some(Role::Link));
        assert_eq!(mouse_role(&[0x85]), None);
    }
    #[test]
    fn filter_input() {
        assert!(!candidate(M5, 1, 2));
        assert!(!candidate(0xd030, 1, 6));
        assert!(!candidate(0xdead, 0xff60, 0x61));
        assert!(candidate(0xd030, 0xff60, 0x61));
        assert!(candidate(0xd029, 0x8c, 1));
    }
}

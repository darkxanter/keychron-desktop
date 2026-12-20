use crate::{
    device::{self, Scan, Target, Unit},
    monitor::{self, Alarm},
    protocol::{Change, Power, Settings},
};
use anyhow::{Result, bail, ensure};
use std::thread::{self, JoinHandle};

// The Qt event loop runs synchronously on the main thread. The C++ side
// borrows Controller only for the duration of run(), never from a worker.
#[allow(unsafe_code)]
#[cxx::bridge(namespace = "keychron")]
mod ffi {
    #[derive(Default)]
    struct Status {
        transport: String,
        charge: String,
        percent: i32,
        charging: bool,
        notify: bool,
    }

    struct Screen {
        mouse: Status,
        keyboard: Status,
        stages: Vec<u16>,
        active: i32,
        brightness: i32,
        profile: i32,
        profiles: i32,
        threshold: u8,
        info: String,
        diagnostics: String,
        message: String,
    }

    enum Action {
        Refresh,
        Dpi,
        Brightness,
        Profile,
    }
    extern "Rust" {
        type Controller;
        fn begin(self: &mut Controller, action: Action, index: i32, value: i32) -> Result<()>;
        fn poll(self: &mut Controller) -> bool;
        fn set_threshold(self: &mut Controller, threshold: u8) -> Result<()>;
        fn screen(self: &mut Controller) -> Screen;
    }
    unsafe extern "C++" {
        include!("keychron-desktop/qt/desktop.h");
        fn run(
            controller: &mut Controller,
            hidden: bool,
            smoke: bool,
            version: &str,
        ) -> Result<i32>;
    }
}

#[derive(Default)]
struct Controller {
    scan: Scan,
    threshold: u8,
    alarms: [Alarm; 2],
    worker: Option<JoinHandle<(Result<Scan>, String)>>,
    message: String,
    smoke: bool,
}

fn status(unit: Option<&Unit>, alarm: &mut Alarm, threshold: u8) -> ffi::Status {
    let c = unit.and_then(|u| u.reading.charge);
    ffi::Status {
        transport: unit
            .map(|u| u.target.transport())
            .unwrap_or_default()
            .into(),
        charge: c.map(|c| c.label()).unwrap_or_else(|| {
            if unit.is_none() {
                "Нет связи".into()
            } else {
                "Заряд недоступен".into()
            }
        }),
        percent: c.map_or(-1, |c| i32::from(c.percent)),
        charging: c.is_some_and(|c| c.power == Power::Charging),
        notify: alarm.update(c, threshold),
    }
}

impl Controller {
    fn change(&self, action: ffi::Action, index: i32, value: i32) -> Result<(Target, Change)> {
        use ffi::Action;
        let unit = match action {
            Action::Dpi => self.scan.mouse.as_ref(),
            Action::Brightness | Action::Profile => self.scan.board.as_ref(),
            _ => None,
        };
        let Some(unit) = unit else {
            bail!("Нет связи с устройством")
        };
        let change = match (action, &unit.reading.settings) {
            (Action::Dpi, Settings::Mouse { dpi: Some(d) }) => Change::Dpi {
                original: *d,
                stage: index.try_into()?,
                value: value.try_into()?,
            },
            (
                Action::Profile,
                Settings::Board {
                    profile: Some((old, _)),
                    ..
                },
            ) => Change::Profile {
                original: *old,
                index: index.try_into()?,
            },
            (
                Action::Brightness,
                Settings::Board {
                    brightness: Some(old),
                    ..
                },
            ) => Change::Brightness {
                original: *old,
                value: value.try_into()?,
            },
            _ => bail!("Настройка недоступна"),
        };
        Ok((unit.target.clone(), change))
    }

    fn begin(&mut self, action: ffi::Action, index: i32, value: i32) -> Result<()> {
        ensure!(!self.smoke && self.worker.is_none(), "Операция недоступна");
        let write = if action == ffi::Action::Refresh {
            None
        } else {
            Some(self.change(action, index, value)?)
        };
        self.worker = Some(thread::Builder::new().name("keychron-hid".into()).spawn(
            move || {
                let message = match write {
                    Some((target, change)) => match device::apply(&target, change) {
                        Ok(()) => "Изменение подтверждено устройством".into(),
                        Err(e) => format!("Изменение не подтверждено · {e:#}"),
                    },
                    None => String::new(),
                };
                (device::scan(false), message)
            },
        )?);
        Ok(())
    }
    fn poll(&mut self) -> bool {
        if !self.worker.as_ref().is_some_and(JoinHandle::is_finished) {
            return false;
        }
        let Some(worker) = self.worker.take() else {
            return false;
        };
        let (scan, message) = worker
            .join()
            .unwrap_or_else(|_| (Err(anyhow::anyhow!("Сбой потока HID")), String::new()));
        self.message = message;
        self.scan = scan.unwrap_or_else(|e| {
            self.message = format!("Ошибка HID · {e:#}");
            Scan::default()
        });
        true
    }
    fn set_threshold(&mut self, threshold: u8) -> Result<()> {
        ensure!(!self.smoke, "Тестовый режим");
        monitor::save(threshold)?;
        self.threshold = threshold;
        Ok(())
    }
    fn screen(&mut self) -> ffi::Screen {
        let s = &self.scan;
        let mut view = ffi::Screen {
            mouse: status(s.mouse.as_ref(), &mut self.alarms[0], self.threshold),
            keyboard: status(s.board.as_ref(), &mut self.alarms[1], self.threshold),
            stages: vec![],
            active: -1,
            brightness: -1,
            profile: -1,
            profiles: 0,
            threshold: self.threshold,
            info: if s.interfaces.is_empty() {
                "USB HID Keychron не обнаружены"
            } else if (s.mouse.is_none() || s.board.is_none()) && !s.notes.is_empty() {
                "Проверьте подключение · см. диагностику"
            } else {
                "Последняя проверка"
            }
            .into(),
            diagnostics: s
                .notes
                .iter()
                .chain(&s.interfaces)
                .cloned()
                .collect::<Vec<_>>()
                .join("\n"),
            message: self.message.clone(),
        };
        if let Some(Settings::Mouse { dpi: Some(d) }) =
            s.mouse.as_ref().map(|u| &u.reading.settings)
        {
            view.stages = d.values[..d.count as usize].to_vec();
            view.active = d.active() as i32;
        }
        if let Some(Settings::Board {
            brightness,
            profile,
        }) = s.board.as_ref().map(|u| &u.reading.settings)
        {
            view.brightness = brightness.map_or(-1, i32::from);
            if let Some((current, total)) = profile {
                view.profile = (*current).into();
                view.profiles = (*total).into();
            }
        }
        view
    }
}

pub fn run(hidden: bool, smoke: bool) -> Result<()> {
    let mut state = Controller {
        scan: if smoke { preview() } else { Scan::default() },
        threshold: if smoke {
            monitor::DEFAULT
        } else {
            monitor::load()
        },
        smoke,
        ..Default::default()
    };
    let code = ffi::run(&mut state, hidden, smoke, env!("CARGO_PKG_VERSION"))?;
    ensure!(code == 0, "Ошибка Qt ({code})");
    Ok(())
}

// Used by the offscreen integration test only. Neither HID access nor writing
// settings is permitted when this fixture is selected.
fn preview() -> Scan {
    use crate::protocol::{Charge, Dpi, Reading, Role};
    let sample = |pid, role, percent, settings| {
        Some(Unit {
            target: Target {
                path: Default::default(),
                pid,
                role,
            },
            reading: Reading {
                charge: Charge::decode(percent, 0),
                settings,
            },
        })
    };
    Scan {
        mouse: sample(
            0xd026,
            Role::Link,
            17,
            Settings::Mouse {
                dpi: Some(Dpi {
                    values: [400, 800, 1600, 3200, 5000],
                    stages: [0, 1, 0],
                    count: 5,
                    mode: 1,
                }),
            },
        ),
        board: sample(
            0xd030,
            Role::Keyboard,
            255,
            Settings::Board {
                brightness: Some(140),
                profile: Some((1, 3)),
            },
        ),
        interfaces: vec!["Offline fixture".into()],
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn receiver_status_and_warning_do_not_depend_on_platform() {
        let mut ui = Controller {
            scan: preview(),
            threshold: 20,
            ..Default::default()
        };
        let first = ui.screen();
        assert_eq!(first.mouse.transport, "2,4 ГГц");
        assert_eq!(first.mouse.percent, 17);
        assert!(first.mouse.notify);
        assert_eq!(first.keyboard.percent, -1);
        assert!(!first.keyboard.notify);
        assert!(!ui.screen().mouse.notify);
        ui.scan = Scan::default();
        assert_eq!(ui.screen().mouse.percent, -1);
        assert!(ui.change(ffi::Action::Dpi, 0, 800).is_err());
        ui.scan = preview();
        assert!(!ui.screen().mouse.notify);
    }
    #[test]
    fn controls_follow_the_current_receiver_after_reconnection() {
        let mut ui = Controller {
            scan: preview(),
            ..Default::default()
        };
        for path in ["DevSrvsID:123", "/dev/hidraw11"] {
            ui.scan.mouse.as_mut().unwrap().target.path = std::ffi::CString::new(path).unwrap();
            let (target, change) = ui.change(ffi::Action::Dpi, 2, 1200).unwrap();
            assert_eq!(target.path.to_str().unwrap(), path);
            assert!(matches!(
                change,
                Change::Dpi {
                    stage: 2,
                    value: 1200,
                    ..
                }
            ));
        }
        assert!(ui.change(ffi::Action::Brightness, 0, 256).is_err());
        assert!(ui.change(ffi::Action::Profile, -1, 0).is_err());
    }
}

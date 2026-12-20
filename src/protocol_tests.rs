use super::*;
use std::{cell::RefCell, collections::VecDeque};

type Exchange = (Vec<u8>, Vec<u8>);
#[derive(Default)]
struct Fake(RefCell<VecDeque<Exchange>>);
impl Fake {
    fn add(&self, cmd: &[u8], reply: &[u8]) {
        self.0
            .borrow_mut()
            .push_back((cmd.to_vec(), reply.to_vec()))
    }
    fn finish(&self) {
        assert!(self.0.borrow().is_empty())
    }
    fn feature(&self, status: &[u8]) {
        self.add(&[6], &[6, 2, 0, 0x34, 0x34, 0x68, 0xd0, 0, 1, 1, 17, 1]);
        self.add(&[7], status)
    }
    fn keyboard(&self, bright: u8, profile: u8) {
        self.add(&[1], &[1, 0, 12, 0x34, 0x34, 0x0e, 0xa1]);
        self.add(&[8, 3, 1], &[8, 3, 1, bright]);
        self.add(&[0xa9, 16], &[0xa9, 16, profile, 3]);
        self.add(&[0xa7, 49, 255, 255], &[0xa7, 49, 255, 255])
    }
}
impl Wire for Fake {
    fn query(&self, request: &[u8]) -> Result<Vec<u8>> {
        let (cmd, data) = self.0.borrow_mut().pop_front().expect("unexpected report");
        assert_eq!(cmd, request);
        ensure!(!data.is_empty(), "device offline");
        Ok(data)
    }
    fn set_dpi(&self, packet: &[u8]) -> Result<()> {
        self.query(packet).map(drop)
    }
}

const STATUS: [u8; 20] = [
    7, 0, 0x20, 0x21, 0, 144, 1, 32, 3, 64, 6, 128, 12, 136, 19, 0, 5, 4, 0, 0,
];

#[test]
fn m5_feature_charging_and_dpi() {
    let f = Fake::default();
    f.feature(&STATUS);
    let s = mouse(&f, Role::Feature, 0xd026).unwrap();
    assert_eq!(s.charge, Charge::decode(17, 1));
    let Settings::Mouse { dpi: Some(d) } = s.settings else {
        panic!()
    };
    assert_eq!(d.values, [400, 800, 1600, 3200, 5000]);
    assert_eq!(d.active(), 1);
    f.finish()
}
#[test]
fn link_km_third_slot_and_charge_byte() {
    let f = Fake::default();
    f.add(&[2, 1], &[2, 0, 0, 0x34, 0x34, 0x29, 0xd0]);
    let mut slots = [0; 17];
    slots[0] = 3;
    slots[12..].copy_from_slice(&[0x34, 0x34, 0x68, 0xd0, 1]);
    f.add(&[3], &slots);
    let mut s = STATUS;
    s[0] = 6;
    s[19] = 128 + 54;
    f.add(&[6], &s);
    let read = mouse(&f, Role::Link, 0xd029).unwrap();
    assert_eq!(read.charge, Charge::decode(54, 1));
    f.finish()
}
#[test]
fn wrong_or_sleeping_mouse_never_receives_writes() {
    for slot in [[0x34, 0x34, 0x48, 0xd0, 1], [0x34, 0x34, 0x68, 0xd0, 0]] {
        let f = Fake::default();
        f.add(&[6], &[6, 0, 0, 0x34, 0x34, 0x26, 0xd0]);
        f.add(&[3], &[&[3, 1][..], &slot].concat());
        assert!(apply(&f, Role::Feature, 0xd026, change(800)).is_err());
        f.finish()
    }
}
#[test]
fn bad_data_is_not_zero() {
    for p in [101, 127, 255] {
        assert!(Charge::decode(p, 0).is_none())
    }
    assert!(Charge::decode(0, 0).is_some());
    assert!(Charge::decode(13, 3).is_none());
    for n in 0..18 {
        assert!(Dpi::parse(&STATUS[..n], 1).is_none())
    }
    let f = Fake::default();
    f.add(&[6], &[6, 0]);
    assert!(mouse(&f, Role::Feature, M5).is_err());
}
fn change(value: u16) -> Change {
    Change::Dpi {
        original: Dpi::parse(&STATUS, 1).unwrap(),
        stage: 2,
        value,
    }
}
#[test]
fn preserves_other_modes_and_checks_readback() {
    for accepted in [false, true] {
        let f = Fake::default();
        f.feature(&STATUS);
        f.add(
            &[64, 0, 2, 0, 144, 1, 32, 3, 176, 4, 128, 12, 136, 19, 5],
            &[64],
        );
        let mut after = STATUS;
        if accepted {
            after[3] = 0x22;
            after[9..11].copy_from_slice(&1200u16.to_le_bytes())
        }
        f.feature(&after);
        assert_eq!(
            apply(&f, Role::Feature, 0xd026, change(1200)).is_ok(),
            accepted
        );
        f.finish()
    }
}
#[test]
fn reject_invalid_and_stale_dpi_before_write() {
    for value in [0, 123, 12050, 800] {
        let f = Fake::default();
        let mut s = STATUS;
        if value == 800 {
            s[3] = 0x20
        }
        f.feature(&s);
        assert!(apply(&f, Role::Feature, 0xd026, change(value)).is_err());
        f.finish()
    }
}
#[test]
fn k10_via_identity_and_unsupported_battery_echo() {
    let f = Fake::default();
    f.keyboard(70, 1);
    let s = keyboard(&f, 0xd030).unwrap();
    assert_eq!(
        s.settings,
        Settings::Board {
            brightness: Some(70),
            profile: Some((1, 3))
        }
    );
    assert!(s.charge.is_none());
    f.finish()
}
#[test]
fn receiver_fallback_requires_connected_keyboard() {
    let f = Fake::default();
    f.add(&[1], &[]);
    f.add(&[0xb2], &[0xb2, 0, 0x34, 0x34, 0xa0, 0x0e, 0]);
    assert!(keyboard(&f, 0xd030).is_err());
    f.add(&[1], &[]);
    f.add(&[0xb2], &[0xb2, 0, 0x34, 0x34, 0xa0, 0x0e, 1]);
    f.add(&[0xa7, 49, 255, 255], &[0xa7, 49, 53, 0]);
    assert_eq!(keyboard(&f, 0xd030).unwrap().charge, Charge::decode(53, 0));
    f.finish()
}
#[test]
fn companion_requires_real_voltage_and_model() {
    assert_eq!(
        Charge::companion(&[0xa4, 15, 0x10, 0x0e, 0, 4, 1]),
        Charge::decode(15, 0)
    );
    assert!(Charge::companion(&[0xa4, 15, 0x10, 0x0e, 0, 4, 2]).is_none());
    assert!(Charge::companion(&[0xa4, 0, 0, 0, 0, 1, 1]).is_none());
}
#[test]
fn verify_he_and_brightness() {
    let f = Fake::default();
    f.keyboard(70, 1);
    f.add(&[0xa9, 17, 2], &[0xa9, 17, 2]);
    f.keyboard(70, 2);
    apply(
        &f,
        Role::Keyboard,
        0xd030,
        Change::Profile {
            original: 1,
            index: 2,
        },
    )
    .unwrap();
    f.keyboard(70, 2);
    f.add(&[7, 3, 1, 48], &[7, 3, 1, 48]);
    f.add(&[8, 3, 1], &[8, 3, 1, 48]);
    f.add(&[9, 3], &[9, 3]);
    f.keyboard(48, 2);
    apply(
        &f,
        Role::Keyboard,
        0xd030,
        Change::Brightness {
            original: 70,
            value: 48,
        },
    )
    .unwrap();
    f.finish()
}

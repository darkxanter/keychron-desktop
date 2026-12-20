use crate::{
    device::{self, Scan, Target, Unit},
    monitor::{self, Alarm},
    protocol::{Change, Charge, Settings},
    tray::Indicator,
};
use anyhow::Result;
use async_channel::Sender;
use gtk::{
    Application, ApplicationWindow, Box as Panel, Button, Label,
    Orientation::{Horizontal, Vertical},
    gio, glib,
    prelude::*,
};
use ksni::blocking::TrayMethods;
use std::{thread, time::Duration};

const NAMES: [&str; 2] = ["Keychron M5 1K", "Keychron K10 HE"];
const APP_ID: &str = "io.github.darkxanter.KeychronDesktop";

pub enum Event {
    Show,
    Quit,
    Refresh,
    Tray(bool),
    Threshold(u8),
    Apply(Target, Change),
    Done(Box<Result<Scan>>, Option<String>),
}
fn dispatch(tx: &Sender<Event>, event: Event) {
    let _ = tx.try_send(event);
}

pub fn run(hidden: bool) -> Result<()> {
    gtk::init()?;
    glib::set_application_name("Keychron Desktop");
    let app = Application::builder().application_id(APP_ID).build();
    app.connect_activate(move |app| {
        if let Some(w) = app
            .windows()
            .into_iter()
            .find(|w| w.is::<ApplicationWindow>())
        {
            w.present();
            return;
        }
        start(app, hidden);
    });
    let status = app.run_with_args(&["keychron-desktop"]);
    anyhow::ensure!(status == glib::ExitCode::SUCCESS, "Ошибка запуска GTK");
    Ok(())
}

fn label(text: &str, class: &str) -> Label {
    let l = Label::new(Some(text));
    l.set_xalign(0.);
    l.set_wrap(true);
    if !class.is_empty() {
        l.add_css_class(class)
    }
    l
}
fn button(text: &str, tx: &Sender<Event>, event: fn() -> Event) -> Button {
    let b = Button::with_label(text);
    let send = tx.clone();
    b.connect_clicked(move |_| dispatch(&send, event()));
    b
}
fn padded(spacing: i32, pad: i32) -> Panel {
    Panel::builder()
        .orientation(Vertical)
        .spacing(spacing)
        .margin_top(pad)
        .margin_bottom(pad)
        .margin_start(pad)
        .margin_end(pad)
        .build()
}
#[derive(Default)]
struct Card {
    target: Option<(Target, Settings)>,
    controls: Option<Panel>,
}
impl Card {
    fn render(&mut self, i: usize, unit: Option<&Unit>, tx: &Sender<Event>) -> gtk::Frame {
        let frame = gtk::Frame::new(None);
        let body = padded(12, 18);
        frame.set_child(Some(&body));
        let heading = Panel::new(Horizontal, 12);
        let icon =
            gtk::Image::from_icon_name(["input-mouse-symbolic", "input-keyboard-symbolic"][i]);
        icon.set_pixel_size(28);
        heading.append(&icon);
        let title = label(NAMES[i], "device-title");
        title.set_hexpand(true);
        heading.append(&title);
        body.append(&heading);
        let Some(u) = unit else {
            *self = Self::default();
            body.append(&label(
                "Нет связи · проверьте приёмник или USB-кабель",
                "dim-label",
            ));
            return frame;
        };
        heading.append(&label(u.target.transport(), "dim-label"));
        if let Some(c) = u.reading.charge {
            let line = Panel::new(Horizontal, 14);
            let bar = gtk::ProgressBar::new();
            bar.set_hexpand(true);
            bar.set_valign(gtk::Align::Center);
            bar.set_fraction(f64::from(c.percent) / 100.);
            line.append(&bar);
            line.append(&label(&c.label(), "charge"));
            body.append(&line);
        } else {
            body.append(&label("Устройство не передало уровень заряда", "dim-label"));
        }
        // A battery poll must not throw away an edit in progress.
        let key = (u.target.clone(), u.reading.settings.clone());
        if self.target.as_ref() != Some(&key) {
            let controls = Panel::new(Vertical, 10);
            build_controls(&controls, u, tx);
            self.target = Some(key);
            self.controls = Some(controls)
        }
        if let Some(controls) = &self.controls {
            if let Some(parent) = controls.parent().and_downcast::<Panel>() {
                parent.remove(controls)
            }
            body.append(controls)
        }
        frame
    }
}
fn build_controls(body: &Panel, u: &Unit, tx: &Sender<Event>) {
    match u.reading.settings {
        Settings::Mouse { dpi: Some(d) } => {
            let row = Panel::new(Horizontal, 8);
            row.append(&label("DPI", ""));
            let stages = gtk::ComboBoxText::new();
            for j in 0..d.count {
                stages.append_text(&format!("Ступень {}", j + 1))
            }
            stages.set_active(Some(d.active() as u32));
            let spin = gtk::SpinButton::with_range(50., 12000., 50.);
            spin.set_value(d.values[d.active()] as f64);
            spin.set_numeric(true);
            let field = spin.clone();
            stages.connect_changed(move |s| {
                if let Some(n) = s.active() {
                    field.set_value(d.values[n as usize] as f64)
                }
            });
            row.append(&stages);
            row.append(&spin);
            row.append(&apply_button(tx, &u.target, move || Change::Dpi {
                original: d,
                stage: stages.active().unwrap_or_default() as usize,
                value: spin.value_as_int() as u16,
            }));
            body.append(&row);
        }
        Settings::Mouse { dpi: None } => body.append(&label("Таблица DPI недоступна", "dim-label")),
        Settings::Board {
            brightness,
            profile,
        } => {
            if let Some((cur, n)) = profile {
                let row = Panel::new(Horizontal, 8);
                let select = gtk::ComboBoxText::new();
                for j in 0..n {
                    select.append_text(&format!("Профиль HE {}", j + 1))
                }
                select.set_active(Some(cur as u32));
                row.append(&select);
                row.append(&apply_button(tx, &u.target, move || Change::Profile {
                    original: cur,
                    index: select.active().unwrap_or_default() as u8,
                }));
                body.append(&row)
            }
            if let Some(b) = brightness {
                let row = Panel::new(Horizontal, 8);
                row.append(&label("Яркость", ""));
                let scale = gtk::Scale::with_range(Horizontal, 0., 255., 1.);
                scale.set_value(b as f64);
                scale.set_hexpand(true);
                scale.set_draw_value(true);
                scale.set_value_pos(gtk::PositionType::Right);
                row.append(&scale);
                row.append(&apply_button(tx, &u.target, move || Change::Brightness {
                    original: b,
                    value: scale.value() as u8,
                }));
                body.append(&row)
            }
            if brightness.is_none() && profile.is_none() {
                body.append(&label(
                    "Для настройки подключите клавиатуру в режиме Cable.",
                    "dim-label",
                ))
            }
        }
    }
}
fn apply_button(
    tx: &Sender<Event>,
    target: &Target,
    change: impl Fn() -> Change + 'static,
) -> Button {
    let b = Button::with_label("Применить");
    let (sender, t) = (tx.clone(), target.clone());
    b.connect_clicked(move |_| dispatch(&sender, Event::Apply(t.clone(), change())));
    b
}

struct View {
    window: ApplicationWindow,
    cards: Panel,
    status: Label,
    result: Label,
    details: Label,
    refresh: Button,
    hide: Button,
    tray_status: Label,
    threshold: gtk::SpinButton,
}
impl View {
    fn new(app: &Application, tx: &Sender<Event>, limit: u8) -> Self {
        let style = gtk::CssProvider::new();
        style.load_from_data(".device-title {font-size: 1.15em; font-weight: bold;} .charge {font-weight:bold;} frame {border-radius:12px;} progressbar trough, progressbar progress {min-height:8px; border-radius:4px;} progressbar progress {background:#168977;} .caption {font-size:0.92em;}");
        let window = ApplicationWindow::builder()
            .application(app)
            .title("Keychron Desktop")
            .default_width(570)
            .default_height(660)
            .icon_name(APP_ID)
            .build();
        gtk::style_context_add_provider_for_display(
            &gtk::prelude::WidgetExt::display(&window),
            &style,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        let header = gtk::HeaderBar::new();
        let refresh = button("Обновить", tx, || Event::Refresh);
        let hide = Button::with_label("В трей");
        let weak = window.downgrade();
        hide.connect_clicked(move |_| {
            if let Some(w) = weak.upgrade() {
                w.set_visible(false)
            }
        });
        header.pack_start(&refresh);
        header.pack_end(&hide);
        window.set_titlebar(Some(&header));
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        window.set_child(Some(&scroll));
        let root = padded(14, 20);
        scroll.set_child(Some(&root));
        let status = label("Поиск устройств…", "dim-label");
        let result = label("", "");
        result.set_visible(false);
        let cards = Panel::new(Vertical, 12);
        root.append(&status);
        root.append(&result);
        root.append(&cards);
        let row = Panel::new(Horizontal, 8);
        let threshold = gtk::SpinButton::with_range(0., 100., 1.);
        threshold.set_numeric(true);
        threshold.set_value(limit as f64);
        let send = tx.clone();
        threshold.connect_value_changed(move |s| {
            dispatch(&send, Event::Threshold(s.value_as_int() as u8))
        });
        row.append(&label("Уведомлять при заряде ≤", ""));
        row.append(&threshold);
        row.append(&label("%   ·   0 отключает уведомления", "dim-label"));
        root.append(&row);
        let tray_status = label("", "dim-label");
        root.append(&tray_status);
        let diagnostics = gtk::Expander::new(Some("Диагностика HID"));
        let details = label("", "caption");
        details.set_selectable(true);
        details.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        diagnostics.set_child(Some(&details));
        root.append(&diagnostics);
        let quit = button("Выйти", tx, || Event::Quit);
        quit.set_halign(gtk::Align::End);
        root.append(&quit);
        Self {
            window,
            cards,
            status,
            result,
            details,
            refresh,
            hide,
            tray_status,
            threshold,
        }
    }
    fn tray(&self, available: bool) {
        self.hide.set_visible(available);
        self.window.set_hide_on_close(available);
        self.tray_status.set_text(if available {
            "Закрытие окна оставляет мониторинг в трее."
        } else {
            "Трей недоступен. При закрытии окна мониторинг остановится."
        });
        if !available {
            self.window.present()
        }
    }
    fn busy(&self, b: bool) {
        self.cards.set_sensitive(!b);
        self.refresh.set_sensitive(!b);
        if b {
            self.status.set_text("Чтение устройств…")
        }
    }
    fn message(&self, msg: &str) {
        self.result.set_text(msg);
        self.result.set_visible(!msg.is_empty());
    }
    fn render(&self, s: &Scan, tx: &Sender<Event>, cards: &mut [Card; 2]) {
        while let Some(c) = self.cards.first_child() {
            self.cards.remove(&c)
        }
        self.cards.append(&cards[0].render(0, s.mouse.as_ref(), tx));
        self.cards.append(&cards[1].render(1, s.board.as_ref(), tx));
        let time = glib::DateTime::now_local()
            .and_then(|t| t.format("%H:%M:%S"))
            .unwrap_or_default();
        let summary = if s.interfaces.is_empty() {
            "USB HID Keychron не обнаружены"
        } else if (s.board.is_none() || s.mouse.is_none()) && !s.notes.is_empty() {
            "Есть ошибки подключения · см. диагностику"
        } else {
            "Последняя проверка"
        };
        self.status.set_text(&format!("{summary}   ·   {time}"));
        self.details.set_text(&format!(
            "{}\n{}",
            s.notes.join("\n"),
            s.interfaces.join("\n")
        ));
    }
}

fn notify(app: &Application, i: usize, c: Charge) {
    let n = gio::Notification::new(&format!("{} · низкий заряд", NAMES[i]));
    n.set_body(Some(&format!(
        "Осталось {}%. Подключите USB-кабель для зарядки.",
        c.percent
    )));
    n.set_icon(&gio::ThemedIcon::new("battery-caution"));
    app.send_notification(Some(if i == 0 { "mouse-low" } else { "keyboard-low" }), &n)
}
fn start(app: &Application, hidden: bool) {
    let (tx, rx) = async_channel::unbounded();
    let mut threshold = monitor::load();
    let view = View::new(app, &tx, threshold);
    let mut levels = [None; 2];
    let tray = Indicator {
        events: tx.clone(),
        levels,
        threshold,
    }
    .assume_sni_available(true)
    .spawn()
    .map_err(|e| eprintln!("Трей: {e}"))
    .ok();
    view.tray(tray.is_some());
    if !hidden {
        view.window.present()
    }
    let app = app.clone();
    let poll = tx.clone();
    let timer = glib::timeout_add_local(Duration::from_secs(120), move || {
        dispatch(&poll, Event::Refresh);
        glib::ControlFlow::Continue
    });
    dispatch(&tx, Event::Refresh);
    glib::spawn_future_local(async move {
        let mut alarms = [Alarm::default(), Alarm::default()];
        let mut busy = false;
        let mut cards = [Card::default(), Card::default()];
        while let Ok(event) = rx.recv().await {
            match event {
                Event::Show => {
                    view.window.present();
                    continue;
                }
                Event::Quit => {
                    timer.remove();
                    app.quit();
                    break;
                }
                Event::Tray(ok) => {
                    view.tray(ok);
                    continue;
                }
                Event::Refresh | Event::Apply(..) => {
                    if busy {
                        continue;
                    }
                    busy = true;
                    view.busy(true);
                    if matches!(event, Event::Apply(..)) {
                        view.message("Применение и проверка…")
                    }
                    let send = tx.clone();
                    thread::spawn(move || {
                        let result = if let Event::Apply(t, c) = event {
                            Some(match device::apply(&t, c) {
                                Ok(()) => "Изменение подтверждено устройством".into(),
                                Err(e) => format!("Изменение не подтверждено · {e:#}"),
                            })
                        } else {
                            None
                        };
                        dispatch(&send, Event::Done(Box::new(device::scan(false)), result));
                    });
                    continue;
                }
                Event::Threshold(n) => {
                    if n == threshold {
                        continue;
                    }
                    if let Err(e) = monitor::save(n) {
                        view.message(&format!("Не удалось сохранить порог · {e}"));
                        view.threshold.set_value(threshold as f64);
                        continue;
                    }
                    threshold = n;
                }
                Event::Done(scan, msg) => {
                    busy = false;
                    view.busy(false);
                    if let Some(m) = msg {
                        cards = Default::default();
                        view.message(&m)
                    }
                    let s = scan.unwrap_or_else(|e| {
                        view.message(&format!("Ошибка чтения HID · {e:#}"));
                        Scan::default()
                    });
                    view.render(&s, &tx, &mut cards);
                    levels = [s.mouse, s.board].map(|u| u.and_then(|u| u.reading.charge));
                }
            }
            for (i, a) in alarms.iter_mut().enumerate() {
                if a.update(levels[i], threshold)
                    && let Some(c) = levels[i]
                {
                    notify(&app, i, c)
                }
            }
            if let Some(handle) = &tray
                && handle
                    .update(|t| {
                        t.levels = levels;
                        t.threshold = threshold
                    })
                    .is_none()
            {
                view.tray(false)
            }
        }
    });
}

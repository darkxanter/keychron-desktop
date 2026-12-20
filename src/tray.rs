use crate::{
    protocol::{Charge, Power},
    ui::Event,
};
use async_channel::Sender;
use ksni::{MenuItem, ToolTip, Tray, menu::StandardItem};

pub struct Indicator {
    pub events: Sender<Event>,
    pub levels: [Option<Charge>; 2],
    pub threshold: u8,
}
impl Indicator {
    fn send(&self, event: Event) {
        let _ = self.events.try_send(event);
    }
    fn line(&self, i: usize) -> String {
        let name = ["M5 1K", "K10 HE"][i];
        let level = self.levels[i]
            .map(Charge::label)
            .unwrap_or_else(|| "нет данных".into());
        format!("{name}   {level}")
    }
}
impl Tray for Indicator {
    fn id(&self) -> String {
        "keychron-desktop".into()
    }
    fn title(&self) -> String {
        "Keychron Desktop".into()
    }
    fn icon_name(&self) -> String {
        if self
            .levels
            .iter()
            .flatten()
            .any(|c| self.threshold > 0 && c.power == Power::Battery && c.percent <= self.threshold)
        {
            "battery-caution"
        } else if self
            .levels
            .iter()
            .flatten()
            .any(|c| c.power == Power::Charging)
        {
            "battery-good-charging"
        } else {
            "input-keyboard"
        }
        .into()
    }
    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            title: self.title(),
            description: format!("{}\n{}", self.line(0), self.line(1)),
            ..Default::default()
        }
    }
    fn activate(&mut self, _x: i32, _y: i32) {
        self.send(Event::Show)
    }
    fn watcher_offline(&self, _reason: ksni::OfflineReason) -> bool {
        self.send(Event::Tray(false));
        true
    }
    fn watcher_online(&self) {
        self.send(Event::Tray(true))
    }
    fn menu(&self) -> Vec<MenuItem<Self>> {
        let mut menu: Vec<_> = (0..2)
            .map(|i| {
                StandardItem {
                    label: self.line(i),
                    enabled: false,
                    ..Default::default()
                }
                .into()
            })
            .collect();
        menu.push(MenuItem::Separator);
        for (label, make) in [
            ("Открыть", (|| Event::Show) as fn() -> Event),
            ("Обновить", || Event::Refresh),
            ("Выйти", || Event::Quit),
        ] {
            menu.push(
                StandardItem {
                    label: label.into(),
                    activate: Box::new(move |this: &mut Self| this.send(make())),
                    ..Default::default()
                }
                .into(),
            )
        }
        menu
    }
}

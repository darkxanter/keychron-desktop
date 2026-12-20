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
    fn category(&self) -> ksni::Category {
        ksni::Category::Hardware
    }
    fn icon_name(&self) -> String {
        if self.levels == [None, None] {
            "input-keyboard".into()
        } else {
            String::new()
        }
    }
    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        let Some(c) = self.levels[0].or(self.levels[1]) else {
            return Vec::new();
        };
        [22, 32, 48, 64]
            .into_iter()
            .filter_map(|size| badge(c, self.threshold, size).ok())
            .collect()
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

// Render at the requested panel sizes. Cairo uses native-endian ARGB,
// while the StatusNotifierItem D-Bus API expects network byte order.
fn badge(c: Charge, threshold: u8, size: i32) -> anyhow::Result<ksni::Icon> {
    use gtk::cairo::{Context, FontSlant, FontWeight, Format, ImageSurface};
    let surface = ImageSurface::create(Format::ARgb32, size, size)?;
    let ctx = Context::new(&surface)?;
    let edge = f64::from(size);
    let (r, g, b) = if c.power == Power::Charging {
        (0.48, 0.78, 1.)
    } else if c.power == Power::Battery && threshold != 0 && c.percent <= threshold {
        (1., 0.53, 0.35)
    } else {
        (0.35, 0.88, 0.73)
    };
    ctx.set_source_rgb(r, g, b);
    ctx.set_line_cap(gtk::cairo::LineCap::Round);
    ctx.set_line_width(edge * 0.28);
    ctx.rectangle(edge * 0.17, edge * 0.20, edge * 0.66, edge * 0.60);
    ctx.set_line_join(gtk::cairo::LineJoin::Round);
    ctx.fill_preserve()?;
    ctx.stroke()?;
    ctx.set_source_rgb(0.05, 0.12, 0.15);
    ctx.select_font_face("Sans", FontSlant::Normal, FontWeight::Bold);
    ctx.set_font_size(edge * if c.percent == 100 { 0.41 } else { 0.61 });
    let text = c.percent.to_string();
    let bounds = ctx.text_extents(&text)?;
    ctx.move_to(
        (edge - bounds.width()) / 2. - bounds.x_bearing(),
        (edge - bounds.height()) / 2. - bounds.y_bearing(),
    );
    ctx.show_text(&text)?;
    drop(ctx);
    let mut data = Vec::new();
    surface.with_data(|bytes| {
        for pixel in bytes.as_chunks::<4>().0 {
            data.extend_from_slice(&u32::from_ne_bytes(*pixel).to_be_bytes())
        }
    })?;
    Ok(ksni::Icon {
        width: size,
        height: size,
        data,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tray_reports_mouse_with_both_devices_and_routes_click() {
        let (events, rx) = async_channel::unbounded();
        let mut t = Indicator {
            events,
            levels: [None, None],
            threshold: 20,
        };
        assert!(!t.icon_name().is_empty());
        assert!(t.icon_pixmap().is_empty());
        t.levels = [Charge::decode(13, 0), Charge::decode(100, 2)];
        assert!(t.icon_name().is_empty());
        let tooltip = t.tool_tip();
        assert!(tooltip.description.contains("13%") && tooltip.description.contains("100%"));
        let icons = t.icon_pixmap();
        assert_eq!(icons.len(), 4);
        for icon in icons {
            assert_eq!(icon.data.len(), (icon.width * icon.height * 4) as usize);
            assert!(
                icon.data
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|p| p[0] == 255 && p[1] > p[2])
            );
        }
        t.activate(0, 0);
        assert!(matches!(rx.try_recv(), Ok(Event::Show)));
    }
}

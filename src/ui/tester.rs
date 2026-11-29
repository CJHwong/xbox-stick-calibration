use super::range::{AMBER, GREEN};
use crate::Pad;
use eframe::egui::{self, Color32, RichText, Stroke};

const EDGE: Color32 = Color32::from_rgb(45, 77, 49);
const MUTED: Color32 = Color32::from_rgb(163, 187, 164);
const PANEL: Color32 = Color32::from_rgb(8, 16, 10);
const BUTTONS: [(&str, u16); 15] = [
    ("A", 0x1000),
    ("B", 0x2000),
    ("X", 0x4000),
    ("Y", 0x8000),
    ("Xbox", crate::GUIDE_BUTTON),
    ("Up", 0x0001),
    ("Down", 0x0002),
    ("Left", 0x0004),
    ("Right", 0x0008),
    ("View", 0x0020),
    ("LB", 0x0100),
    ("RB", 0x0200),
    ("LS", 0x0040),
    ("RS", 0x0080),
    ("Menu", 0x0010),
];

#[derive(Default)]
pub struct Tester {
    previous: u16,
    tested: u16,
    triggers: [u8; 2],
    limits: Option<[(i16, i16); 4]>,
}

impl Tester {
    pub fn observe(&mut self, pad: Option<Pad>) {
        let Some(pad) = pad else {
            self.previous = 0;
            return;
        };
        let pressed = pad.buttons & !self.previous;
        self.previous = pad.buttons;
        self.tested |= pressed;
        self.triggers[0] = self.triggers[0].max(pad.lt);
        self.triggers[1] = self.triggers[1].max(pad.rt);
        let axes = [pad.lx, pad.ly, pad.rx, pad.ry];
        let limits = self
            .limits
            .get_or_insert_with(|| axes.map(|value| (value, value)));
        for ((low, high), value) in limits.iter_mut().zip(axes) {
            *low = (*low).min(value);
            *high = (*high).max(value);
        }
    }

    fn reset(&mut self, pad: Option<Pad>) {
        *self = Self {
            previous: pad.map_or(0, |reading| reading.buttons),
            ..Self::default()
        };
        self.observe(pad);
    }

    pub fn show(&mut self, ui: &mut egui::Ui, pad: Option<Pad>) {
        let tested = BUTTONS
            .iter()
            .filter(|(_, mask)| self.tested & mask != 0)
            .count();
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!("{tested} / {} buttons tested", BUTTONS.len())).strong(),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(super::control("Reset history")).clicked() {
                    self.reset(pad);
                }
            });
        });
        if pad.is_none() {
            ui.colored_label(MUTED, "Connect an Xbox controller to test its inputs.");
        }
        let width = ui.available_width();
        if width < 685.0 {
            self.controller_card(ui, pad);
            self.readings_card(ui, pad);
            return;
        }
        ui.horizontal_top(|ui| {
            let right = (width * 0.33).clamp(226.0, 280.0);
            let left = width - right - ui.spacing().item_spacing.x;
            ui.allocate_ui_with_layout(
                egui::vec2(left, 0.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(left);
                    self.controller_card(ui, pad);
                },
            );
            ui.allocate_ui_with_layout(
                egui::vec2(right, 0.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(right);
                    self.readings_card(ui, pad);
                },
            );
        });
    }

    fn card() -> egui::Frame {
        egui::Frame::new()
            .fill(PANEL)
            .stroke(Stroke::new(1.0_f32, EDGE))
            .inner_margin(12)
            .corner_radius(2)
    }

    fn controller_card(&self, ui: &mut egui::Ui, pad: Option<Pad>) {
        Self::card().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            super::gamepad_view::paint(ui, pad);
            ui.separator();
            ui.strong("Button presses");
            self.buttons(ui, pad);
        });
    }

    fn readings_card(&self, ui: &mut egui::Ui, pad: Option<Pad>) {
        Self::card().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            self.trigger(
                ui,
                "Left trigger",
                pad.map(|value| value.lt),
                self.triggers[0],
            );
            self.trigger(
                ui,
                "Right trigger",
                pad.map(|value| value.rt),
                self.triggers[1],
            );
            ui.separator();
            self.stick(ui, "Left stick", pad.map(|value| [value.lx, value.ly]), 0);
            ui.separator();
            self.stick(ui, "Right stick", pad.map(|value| [value.rx, value.ry]), 2);
        });
    }
    fn buttons(&self, ui: &mut egui::Ui, pad: Option<Pad>) {
        let width = ((ui.available_width() - 4.0 * 4.0) / 5.0).floor();
        egui::Grid::new("tested_buttons")
            .spacing([4.0, 4.0])
            .show(ui, |ui| {
                for row in BUTTONS.chunks(5) {
                    for &(name, mask) in row {
                        let held = pad.is_some_and(|reading| reading.buttons & mask != 0);
                        let (color, fill) = if held {
                            (PANEL, GREEN)
                        } else if self.tested & mask != 0 {
                            (GREEN, Color32::from_rgb(18, 48, 24))
                        } else {
                            (MUTED, PANEL)
                        };
                        let (rect, response) =
                            ui.allocate_exact_size(egui::vec2(width, 23.0), egui::Sense::hover());
                        ui.painter().rect(
                            rect,
                            2,
                            fill,
                            Stroke::new(1.0_f32, EDGE),
                            egui::StrokeKind::Inside,
                        );
                        ui.painter().text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            name,
                            egui::FontId::monospace(12.5),
                            color,
                        );
                        response.on_hover_text(if held {
                            "Held"
                        } else if self.tested & mask != 0 {
                            "Tested"
                        } else {
                            "Untested"
                        });
                    }
                    ui.end_row();
                }
            });
    }
    fn trigger(&self, ui: &mut egui::Ui, name: &str, current: Option<u8>, peak: u8) {
        ui.strong(name);
        let reading =
            current.map_or_else(|| "Offline".to_owned(), |value| format!("{value} / 255"));
        ui.horizontal(|ui| {
            ui.label(RichText::new(reading).monospace().color(GREEN));
            ui.label(RichText::new(format!("Peak {peak}")).color(MUTED));
        });
        let (bar, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 6.0), egui::Sense::hover());
        let painter = ui.painter();
        painter.rect_filled(bar, 3, EDGE);
        let value = f32::from(current.unwrap_or(0)) / 255.0;
        if value > 0.0 {
            let mut fill = bar;
            fill.set_right(bar.left() + bar.width() * value);
            painter.rect_filled(fill, 3, GREEN);
        }
        if peak > 0 {
            let marker = bar.left() + (bar.width() - 1.0) * f32::from(peak) / 255.0;
            painter.vline(marker, bar.top()..=bar.bottom(), (2.0, AMBER));
        }
    }

    fn stick(&self, ui: &mut egui::Ui, name: &str, current: Option<[i16; 2]>, offset: usize) {
        ui.strong(name);
        egui::Grid::new(name).spacing([8.0, 3.0]).show(ui, |ui| {
            for label in ["Axis", "Raw", "Min", "Max"] {
                ui.label(RichText::new(label).color(MUTED).small());
            }
            ui.end_row();
            for (index, label) in ["X", "Y"].into_iter().enumerate() {
                ui.label(label);
                let bounds = self.limits.map(|axes| axes[offset + index]);
                for reading in [
                    current.map(|axes| axes[index]),
                    bounds.map(|axis| axis.0),
                    bounds.map(|axis| axis.1),
                ] {
                    let text =
                        reading.map_or_else(|| String::from(".."), |value| value.to_string());
                    ui.monospace(text);
                }
                ui.end_row();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reset_requires_a_fresh_press_to_mark_a_held_button_again() {
        let mut tester = Tester::default();
        let held = Some(Pad {
            buttons: 0x1800,
            ..Pad::default()
        });
        tester.observe(held);
        tester.observe(held);
        assert_ne!(tester.tested & 0x1000, 0);
        tester.reset(held);
        tester.observe(held);
        assert_eq!(tester.tested, 0);
        tester.observe(Some(Pad::default()));
        tester.observe(held);
        assert_ne!(tester.tested & 0x1000, 0);
        tester.observe(Some(Pad {
            buttons: crate::GUIDE_BUTTON,
            ..Pad::default()
        }));
        assert_ne!(tester.tested & crate::GUIDE_BUTTON, 0);
    }

    #[test]
    fn records_observed_extremes_across_disconnect_without_inventing_center() {
        let mut tester = Tester::default();
        tester.observe(Some(Pad {
            lt: 210,
            lx: 9000,
            ry: -32000,
            ..Pad::default()
        }));
        tester.observe(None);
        tester.observe(Some(Pad {
            lt: 40,
            lx: 8000,
            ry: -1000,
            ..Pad::default()
        }));
        assert_eq!(tester.triggers, [210, 0]);
        let limits = tester.limits.unwrap();
        assert_eq!(limits[0], (8000, 9000));
        assert_eq!(limits[3], (-32000, -1000));
        tester.reset(None);
        assert_eq!(tester.limits, None);
        assert_eq!(tester.triggers, [0, 0]);
    }
}

use crate::Pad;
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, FontId, Mesh, Painter, Pos2, Shape, Stroke, Vec2,
};

const WIDTH: f32 = 560.0;
const HEIGHT: f32 = 420.0;
const INK: Color32 = Color32::from_rgb(5, 12, 6);
const SHELL_EDGE: Color32 = Color32::from_rgb(105, 175, 114);
const EDGE: Color32 = Color32::from_rgb(66, 115, 75);
const KEY: Color32 = Color32::from_rgb(16, 33, 20);
const TYPE: Color32 = Color32::from_rgb(181, 216, 185);
const ACTIVE: Color32 = Color32::from_rgb(129, 255, 139);

struct Face {
    letter: &'static str,
    position: Pos2,
    mask: u16,
    color: Color32,
}

const FACE: [Face; 4] = [
    Face {
        letter: "A",
        position: pos2(415.0, 164.0),
        mask: 0x1000,
        color: TYPE,
    },
    Face {
        letter: "B",
        position: pos2(442.0, 137.0),
        mask: 0x2000,
        color: TYPE,
    },
    Face {
        letter: "X",
        position: pos2(388.0, 137.0),
        mask: 0x4000,
        color: TYPE,
    },
    Face {
        letter: "Y",
        position: pos2(415.0, 110.0),
        mask: 0x8000,
        color: TYPE,
    },
];

fn stick_travel(horizontal: i16, vertical: i16) -> Vec2 {
    let unit = |axis: i16| f32::from(axis) / if axis < 0 { 32768.0 } else { 32767.0 };
    let travel = vec2(unit(horizontal), -unit(vertical));
    travel / travel.length().max(1.0)
}

fn contours() -> (Vec<Pos2>, Vec<Pos2>) {
    // Each column defines both edges at the same X, so strips follow the concave grip cutouts.
    let columns = [
        [8., 346., 346.],
        [8., 328., 372.],
        [11., 311., 391.],
        [23., 258., 400.],
        [34., 211., 407.],
        [49., 145., 412.],
        [64., 117., 405.],
        [85., 76., 398.],
        [104., 59., 373.],
        [127., 52., 345.],
        [152., 46., 311.],
        [164., 46., 305.],
        [192., 46., 305.],
        [218., 46., 305.],
        [248., 46., 305.],
        [280., 46., 305.],
    ];
    let mut upper = Vec::new();
    let mut lower = Vec::new();
    for curve in columns.windows(4).step_by(3) {
        for step in 0..12 {
            let blend = step as f32 / 12.0;
            let back = 1.0 - blend;
            let point = |axis| {
                back.powi(3) * curve[0][axis]
                    + 3.0 * back.powi(2) * blend * curve[1][axis]
                    + 3.0 * back * blend.powi(2) * curve[2][axis]
                    + blend.powi(3) * curve[3][axis]
            };
            upper.push(pos2(point(0), point(1)));
            lower.push(pos2(point(0), point(2)));
        }
    }
    for (edge, middle) in [(&mut upper, 46.0), (&mut lower, 305.0)] {
        let reflected: Vec<_> = edge
            .iter()
            .rev()
            .map(|point| pos2(WIDTH - point.x, point.y))
            .collect();
        edge.push(pos2(280.0, middle));
        edge.extend(reflected);
    }
    (upper, lower)
}

struct Drawing {
    painter: Painter,
    origin: Pos2,
    scale: f32,
}

impl Drawing {
    fn point(&self, point: Pos2) -> Pos2 {
        self.origin + point.to_vec2() * self.scale
    }

    fn line(&self, points: &[Pos2], width: f32, color: Color32) {
        let path = points.iter().map(|&point| self.point(point)).collect();
        self.painter
            .add(Shape::line(path, (width * self.scale, color)));
    }

    fn polygon(&self, points: &[Pos2], fill: Color32, edge: Color32) {
        let path = points.iter().map(|&point| self.point(point)).collect();
        self.painter.add(Shape::convex_polygon(
            path,
            fill,
            Stroke::new(self.scale, edge),
        ));
    }

    fn disc(&self, point: Pos2, radius: f32, fill: Color32, edge: Color32) {
        self.painter.circle(
            self.point(point),
            radius * self.scale,
            fill,
            (1.3 * self.scale, edge),
        );
    }

    fn label(&self, point: Pos2, letters: &str, size: f32, color: Color32) {
        self.painter.text(
            self.point(point),
            Align2::CENTER_CENTER,
            letters,
            FontId::proportional(size * self.scale),
            color,
        );
    }

    fn shell(&self) {
        let (upper, lower) = contours();
        let mut mesh = Mesh::default();
        for (top, bottom) in upper.iter().zip(&lower) {
            mesh.colored_vertex(self.point(*top), Color32::from_rgb(20, 39, 25));
            mesh.colored_vertex(self.point(*bottom), Color32::from_rgb(8, 19, 11));
        }
        for strip in 0..upper.len() as u32 - 1 {
            let first = strip * 2;
            mesh.add_triangle(first, first + 1, first + 2);
            mesh.add_triangle(first + 2, first + 1, first + 3);
        }
        self.painter.add(Shape::mesh(mesh));
        self.line(&upper, 1.6, SHELL_EDGE);
        self.line(&lower, 1.6, SHELL_EDGE);
    }

    fn thumb(&self, socket: Pos2, travel: Vec2, pressed: bool, label: &str) {
        self.disc(socket, 45.0, INK, EDGE);
        self.disc(
            socket,
            36.0,
            Color32::from_rgb(11, 24, 14),
            Color32::from_rgb(42, 76, 47),
        );
        let cap = socket + travel * 12.0;
        self.disc(
            cap,
            27.0,
            if pressed { ACTIVE } else { KEY },
            if pressed { ACTIVE } else { SHELL_EDGE },
        );
        self.painter.circle_stroke(
            self.point(cap),
            21.0 * self.scale,
            (0.8 * self.scale, if pressed { INK } else { EDGE }),
        );
        self.label(cap, label, 10.0, if pressed { INK } else { TYPE });
    }

    fn shoulders(&self, right: bool, trigger: u8, pressed: bool) {
        let side = |horizontal, vertical| {
            pos2(
                if right {
                    WIDTH - horizontal
                } else {
                    horizontal
                },
                vertical,
            )
        };
        let mut head = [
            side(118.0, 32.0),
            side(129.0, 13.0),
            side(138.0, 8.0),
            side(169.0, 8.0),
            side(178.0, 14.0),
            side(184.0, 34.0),
        ];
        if right {
            head.reverse();
        }
        self.polygon(&head, INK, if trigger > 0 { ACTIVE } else { EDGE });
        self.label(
            side(151.0, 19.0),
            if right { "RT" } else { "LT" },
            11.5,
            if trigger > 0 { ACTIVE } else { TYPE },
        );
        self.line(&[side(133.0, 28.0), side(169.0, 28.0)], 2.5, EDGE);
        if trigger > 0 {
            self.line(
                &[
                    side(133.0, 28.0),
                    side(133.0 + 36.0 * f32::from(trigger) / 255.0, 28.0),
                ],
                2.5,
                ACTIVE,
            );
        }
        let mut bar = [
            side(100.0, 52.0),
            side(112.0, 37.0),
            side(128.0, 32.0),
            side(166.0, 32.0),
            side(188.0, 38.0),
            side(194.0, 47.0),
        ];
        if right {
            bar.reverse();
        }
        self.polygon(
            &bar,
            if pressed { ACTIVE } else { KEY },
            if pressed { ACTIVE } else { EDGE },
        );
        self.label(
            side(150.0, 40.0),
            if right { "RB" } else { "LB" },
            10.5,
            if pressed { INK } else { TYPE },
        );
    }

    fn dpad(&self, buttons: u16) {
        let center = pos2(212.0, 236.0);
        self.disc(center, 44.0, INK, EDGE);
        for (index, mask) in [0x0001, 0x0008, 0x0002, 0x0004].iter().enumerate() {
            let (sine, cosine) = (index as f32 * std::f32::consts::FRAC_PI_2).sin_cos();
            let rotate = |horizontal, vertical| {
                center
                    + vec2(
                        cosine * horizontal - sine * vertical,
                        sine * horizontal + cosine * vertical,
                    )
            };
            let arrow = [
                rotate(-9.5, -29.0),
                rotate(9.5, -29.0),
                rotate(9.5, -10.0),
                rotate(0.0, -2.0),
                rotate(-9.5, -10.0),
            ];
            let pressed = buttons & mask != 0;
            self.polygon(
                &arrow,
                if pressed { ACTIVE } else { KEY },
                if pressed { ACTIVE } else { EDGE },
            );
        }
    }

    fn face_buttons(&self, buttons: u16) {
        self.disc(pos2(415.0, 137.0), 46.0, KEY, EDGE);
        for key in &FACE {
            let pressed = buttons & key.mask != 0;
            self.disc(
                key.position,
                14.5,
                if pressed { ACTIVE } else { INK },
                if pressed { key.color } else { EDGE },
            );
            self.label(
                key.position,
                key.letter,
                16.0,
                if pressed { INK } else { key.color },
            );
        }
    }

    fn system_keys(&self, buttons: u16) {
        let home = pos2(280.0, 91.0);
        let held = buttons & crate::GUIDE_BUTTON != 0;
        let symbol = if held { INK } else { TYPE };
        self.disc(
            home,
            17.0,
            if held { ACTIVE } else { INK },
            if held { ACTIVE } else { SHELL_EDGE },
        );
        self.line(
            &[
                home + vec2(-5.8, -5.5),
                home + vec2(-1.0, -2.0),
                home + vec2(5.4, 5.3),
            ],
            2.8,
            symbol,
        );
        self.line(
            &[
                home + vec2(5.8, -5.5),
                home + vec2(1.0, -2.0),
                home + vec2(-5.4, 5.3),
            ],
            2.8,
            symbol,
        );
        for (horizontal, mask) in [(240.0, 0x0020), (320.0, 0x0010)] {
            let center = pos2(horizontal, 139.0);
            let pressed = buttons & mask != 0;
            let symbol = if pressed { INK } else { TYPE };
            self.disc(center, 10.0, if pressed { ACTIVE } else { KEY }, EDGE);
            if mask == 0x0010 {
                for offset in [-3.0, 0.0, 3.0] {
                    self.line(
                        &[center + vec2(-4.5, offset), center + vec2(4.5, offset)],
                        1.2,
                        symbol,
                    );
                }
            } else {
                self.line(
                    &[
                        center + vec2(-1.5, -2.0),
                        center + vec2(4.0, -2.0),
                        center + vec2(4.0, 3.0),
                        center + vec2(-1.5, 3.0),
                        center + vec2(-1.5, -2.0),
                    ],
                    1.0,
                    symbol,
                );
                self.line(
                    &[
                        center + vec2(-3.5, 0.0),
                        center + vec2(-4.0, 0.0),
                        center + vec2(-4.0, -4.0),
                        center + vec2(1.5, -4.0),
                    ],
                    1.0,
                    symbol,
                );
            }
        }
    }
}

pub fn paint(ui: &mut egui::Ui, pad: Option<Pad>) {
    let room = (ui.ctx().screen_rect().bottom() - ui.cursor().top() - 155.0).max(160.0);
    let width = ui.available_width().min(590.0).min(room * WIDTH / HEIGHT);
    let scale = width / WIDTH;
    let (area, _) = ui.allocate_exact_size(
        vec2(ui.available_width(), HEIGHT * scale),
        egui::Sense::hover(),
    );
    let mut painter = ui.painter_at(area);
    if pad.is_none() {
        painter.multiply_opacity(0.55);
    }
    let drawing = Drawing {
        painter,
        origin: pos2(area.center().x - width * 0.5, area.top()),
        scale,
    };
    let pad = pad.unwrap_or_default();
    drawing.shoulders(false, pad.lt, pad.buttons & 0x0100 != 0);
    drawing.shoulders(true, pad.rt, pad.buttons & 0x0200 != 0);
    drawing.shell();
    drawing.thumb(
        pos2(143.0, 137.0),
        stick_travel(pad.lx, pad.ly),
        pad.buttons & 0x0040 != 0,
        "L3",
    );
    drawing.thumb(
        pos2(347.0, 236.0),
        stick_travel(pad.rx, pad.ry),
        pad.buttons & 0x0080 != 0,
        "R3",
    );
    drawing.dpad(pad.buttons);
    drawing.face_buttons(pad.buttons);
    drawing.system_keys(pad.buttons);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn face_buttons_follow_the_xbox_diamond() {
        let [bottom, right, left, top] = FACE.map(|control| control.position);
        assert!(bottom.y > right.y && top.y < left.y && right.x > left.x);
        assert_eq!(
            FACE.map(|control| control.mask),
            [0x1000, 0x2000, 0x4000, 0x8000]
        );
    }

    #[test]
    fn positive_y_moves_caps_up_and_diagonals_stay_inside_the_socket() {
        assert_eq!(stick_travel(0, 0), Vec2::ZERO);
        assert_eq!(stick_travel(i16::MIN, 0), vec2(-1.0, 0.0));
        assert_eq!(stick_travel(0, i16::MAX), vec2(0.0, -1.0));
        let diagonal = stick_travel(i16::MAX, i16::MIN);
        assert!((diagonal.length() - 1.0).abs() < 0.0001);
        assert!(diagonal.x > 0.0 && diagonal.y > 0.0);
    }

    #[test]
    fn shell_mesh_keeps_its_lower_grip_outline_below_its_upper_edge() {
        let (upper, lower) = contours();
        for (high, low) in upper.iter().zip(lower.iter()) {
            assert!(high.y <= low.y);
        }
        assert!(upper.windows(2).all(|pair| pair[1].x >= pair[0].x));
        assert!(lower.windows(2).all(|pair| pair[1].x >= pair[0].x));
    }
}

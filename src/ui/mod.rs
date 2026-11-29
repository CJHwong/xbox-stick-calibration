mod gamepad_view;
mod range;
mod tester;
mod tray;

use self::range::{AMBER, GREEN};
use self::tray::{Action, Tray};
use crate::profile::Profile;
use crate::scan::{median, StickScan, SECTORS};
use eframe::egui::{self, Color32, RichText, Stroke, ViewportCommand};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde::Deserialize;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

const INK: Color32 = Color32::from_rgb(3, 7, 4);
const PANEL: Color32 = Color32::from_rgb(8, 16, 10);
const EDGE: Color32 = Color32::from_rgb(45, 77, 49);
const MUTED: Color32 = Color32::from_rgb(163, 187, 164);

fn theme(context: &egui::Context) {
    context.set_theme(egui::Theme::Dark);
    let mut visuals = egui::Visuals::dark();
    visuals.widgets.noninteractive.fg_stroke.color = Color32::from_rgb(193, 217, 194);
    visuals.widgets.noninteractive.bg_stroke.color = EDGE;
    visuals.widgets.inactive.fg_stroke.color = Color32::from_rgb(196, 225, 199);
    visuals.widgets.hovered.fg_stroke.color = GREEN;
    visuals.widgets.active.fg_stroke.color = GREEN;
    visuals.selection.stroke = Stroke::new(1.0_f32, GREEN);
    visuals.panel_fill = INK;
    visuals.window_fill = PANEL;
    visuals.extreme_bg_color = INK;
    visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(18, 32, 20);
    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(34, 64, 40);
    visuals.selection.bg_fill = Color32::from_rgb(30, 67, 36);
    context.set_visuals(visuals);
    context.style_mut(|style| {
        style.spacing.button_padding = egui::vec2(14.0, 8.0);
        style.spacing.item_spacing = egui::vec2(10.0, 8.0);
    });
}

pub(crate) fn control(text: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).size(14.0))
        .frame(true)
        .stroke(Stroke::new(1.0_f32, EDGE))
        .corner_radius(2)
        .min_size(egui::vec2(138.0, 32.0))
}

fn gear(ui: &egui::Ui, response: egui::Response) {
    let center = response.rect.center();
    let color = if response.hovered() { GREEN } else { MUTED };
    let outline = (0..32)
        .map(|index| {
            let angle = index as f32 * std::f32::consts::TAU / 32.0;
            let radius = if index % 4 == 0 || index % 4 == 3 {
                7.0
            } else {
                9.0
            };
            center + egui::vec2(angle.cos(), angle.sin()) * radius
        })
        .collect();
    ui.painter().add(egui::Shape::closed_line(
        outline,
        Stroke::new(1.3_f32, color),
    ));
    ui.painter()
        .circle_stroke(center, 2.7, Stroke::new(1.3_f32, color));
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Options"));
    response.on_hover_text("Options");
}

fn initial_size() -> [f32; 2] {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::{
        HiDpi::GetDpiForSystem,
        WindowsAndMessaging::{SystemParametersInfoW, SPI_GETWORKAREA},
    };
    let mut area = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // The work area excludes the taskbar. Reserve space for the native title bar.
    let ok =
        unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut area as *mut RECT).cast(), 0) };
    if ok == 0 {
        return [880.0, 625.0];
    }
    let scale = unsafe { GetDpiForSystem() }.max(96) as f32 / 96.0;
    [
        (880.0_f32).min((area.right - area.left) as f32 / scale - 20.0),
        (625.0_f32).min((area.bottom - area.top) as f32 / scale - 52.0),
    ]
}

#[derive(Deserialize)]
struct Captures {
    right_y_samples: [Vec<i16>; 3],
}

struct Legacy {
    center: f64,
    margin: f64,
    halfway: f64,
    full: f64,
}

impl Legacy {
    fn load(path: &Path) -> Result<Self, String> {
        let captures: Captures = read_json(path)?;
        let mut groups = captures
            .right_y_samples
            .map(|samples| samples.into_iter().map(f64::from).collect::<Vec<_>>());
        if groups.iter().any(Vec::is_empty) {
            return Err("Missing legacy stick samples.".into());
        }
        let [center, halfway, full] = groups
            .each_mut()
            .map(|group| median(group).round_ties_even());
        let margin = groups[0]
            .iter()
            .map(|value| (value - center).abs() + 32.0)
            .fold(128.0, f64::max);
        if center + margin >= 32767.0 || center - margin - halfway < 512.0 || halfway - full < 512.0
        {
            return Err("Invalid legacy stick samples.".into());
        }
        Ok(Self {
            center,
            margin,
            halfway,
            full,
        })
    }

    fn preview(&self, vertical: i16) -> i16 {
        let raw = f64::from(vertical);
        let bottom = self.center - self.margin;
        let top = self.center + self.margin;
        let corrected = if raw > top {
            32767.0 * (raw - top) / (32767.0 - top)
        } else if raw >= bottom {
            0.0
        } else if raw >= self.halfway {
            -16384.0 * (bottom - raw) / (bottom - self.halfway)
        } else {
            -16384.0 - 16384.0 * (self.halfway - raw) / (self.halfway - self.full)
        };
        corrected.round_ties_even() as i16
    }
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, String> {
    let source = fs::read(path).map_err(|error| error.to_string())?;
    serde_json::from_slice(&source).map_err(|error| error.to_string())
}

struct Play {
    child: Child,
    diagnostics: Receiver<String>,
    last_message: String,
    stopping: bool,
}

impl Play {
    fn start() -> Result<Self, String> {
        let exe = std::env::current_exe().map_err(|error| error.to_string())?;
        let mut command = Command::new(exe);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000); // CREATE_NO_WINDOW
        }
        let mut child = command
            .arg("--play")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| error.to_string())?;
        let errors = child.stderr.take().expect("stderr pipe requested");
        let (sender, diagnostics) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(errors).lines().map_while(Result::ok) {
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            child,
            diagnostics,
            last_message: String::new(),
            stopping: false,
        })
    }

    fn stop(&mut self) {
        if let Some(mut pipe) = self.child.stdin.take() {
            // EOF also asks the worker to release the physical controller.
            let _ = pipe.write_all(b"stop\n");
        }
        self.stopping = true;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Calibration,
    Tester,
}

#[cfg(feature = "bundled-drivers")]
enum DriverSetup {
    Idle,
    Offer(Vec<&'static str>),
    Installing {
        result: Receiver<Result<(), String>>,
        resume_play: bool,
    },
}

struct Window {
    page: Page,
    tester: tester::Tester,
    last_pad: Option<crate::Pad>,
    tray: Option<Tray>,
    hidden: bool,
    quitting: bool,
    path: PathBuf,
    legacy: Option<Legacy>,
    saved: Option<[Profile; 2]>,
    scans: [StickScan; 2],
    scanning: bool,
    slot: Option<u32>,
    next_poll: Instant,
    started: Instant,
    previous: u16,
    points: [[i16; 2]; 2],
    play: Option<Play>,
    #[cfg(feature = "bundled-drivers")]
    setup: DriverSetup,
    notice: String,
}

impl Window {
    fn new(folder: PathBuf, tray: Result<Tray, String>) -> Self {
        let path = folder.join("circles.json");
        let mut notice = String::new();
        let saved = path
            .exists()
            .then(|| read_json::<[Profile; 2]>(&path))
            .and_then(|result| match result {
                Ok(profiles) if profiles.iter().all(Profile::valid) => Some(profiles),
                _ => {
                    notice =
                        "Could not load circles.json. Circle both sticks to save a new profile."
                            .into();
                    None
                }
            });
        let legacy_path = folder.join("profile.json");
        let legacy = legacy_path
            .exists()
            .then(|| Legacy::load(&legacy_path))
            .and_then(|result| {
                result
                    .map_err(|error| notice = format!("Legacy calibration: {error}"))
                    .ok()
            });
        if let Err(error) = crate::cloak::recover() {
            notice = format!("Could not restore controller visibility. {error}");
        }
        let tray = tray
            .map_err(|reason| {
                notice = format!("Tray unavailable. {reason}");
            })
            .ok();
        let scans = Self::scans(&legacy);
        Self {
            page: Page::Calibration,
            tester: Default::default(),
            last_pad: None,
            tray,
            hidden: false,
            quitting: false,
            path,
            legacy,
            scans,
            scanning: saved.is_none(),
            saved,
            slot: None,
            previous: 0,
            started: Instant::now(),
            next_poll: Instant::now(),
            points: [[0; 2]; 2],
            play: None,
            #[cfg(feature = "bundled-drivers")]
            setup: DriverSetup::Idle,
            notice,
        }
    }

    fn scans(legacy: &Option<Legacy>) -> [StickScan; 2] {
        [
            StickScan::new(None),
            StickScan::new(legacy.as_ref().map(|prior| prior.center - prior.halfway)),
        ]
    }

    fn reset(&mut self) {
        self.scans = Self::scans(&self.legacy);
        self.scanning = true;
        self.notice.clear();
    }

    fn save(&mut self) -> Result<(), String> {
        let [Some(left), Some(right)] = self.scans.each_ref().map(|scan| scan.profile.clone())
        else {
            return Err("Release both sticks after completing the rings.".into());
        };
        let profiles = [left, right];
        let bytes = serde_json::to_vec(&profiles).map_err(|error| error.to_string())?;
        let temp = self
            .path
            .with_extension(format!("{}.tmp", std::process::id()));
        fs::write(&temp, bytes).map_err(|error| error.to_string())?;
        fs::rename(&temp, &self.path).map_err(|error| error.to_string())?;
        self.saved = Some(profiles);
        self.scanning = false;
        self.notice.clear();
        Ok(())
    }

    fn poll(&mut self) {
        let now = Instant::now();
        if now < self.next_poll {
            return;
        }
        let old_slot = self.slot;
        let read = if self.page == Page::Tester {
            crate::read_tester_pad
        } else {
            crate::read_pad
        };
        let reading = match old_slot {
            Some(slot) => read(slot).map(|pad| (slot, pad)),
            None => (0..4).find_map(|slot| read(slot).map(|pad| (slot, pad))),
        };
        let Some((slot, pad)) = reading else {
            if old_slot.is_some() && self.scanning {
                self.reset();
            }
            self.slot = None;
            self.last_pad = None;
            self.tester.observe(None);
            self.next_poll = now + Duration::from_millis(400);
            return;
        };
        self.slot = Some(slot);
        let pressed = if old_slot.is_some() {
            pad.buttons & !self.previous
        } else {
            0
        };
        self.previous = pad.buttons;
        self.last_pad = Some(pad);
        self.points = [[pad.lx, pad.ly], [pad.rx, pad.ry]];
        if self.page == Page::Tester {
            self.tester.observe(Some(pad));
            return;
        }
        if pressed & 0x2000 != 0 {
            self.reset();
        }
        if self.scanning {
            for (scan, point) in self.scans.iter_mut().zip(self.points) {
                scan.feed(point, self.started.elapsed().as_secs_f64());
            }
        }
        if self.complete() && self.scanning && pressed & 0x1000 != 0 {
            self.save_or_report();
        }
    }

    fn complete(&self) -> bool {
        self.scans.iter().all(|scan| scan.profile.is_some())
    }

    fn save_or_report(&mut self) {
        if let Err(error) = self.save() {
            self.notice = format!("Could not save the profile. {error}");
        }
    }

    fn profile(&self, stick: usize) -> Option<&Profile> {
        self.scans[stick]
            .profile
            .as_ref()
            .or_else(|| self.saved.as_ref().map(|pair| &pair[stick]))
    }

    fn stick_view(&self, ui: &mut egui::Ui, stick: usize) {
        let scan = &self.scans[stick];
        let covered = scan.coverage.iter().filter(|&&hit| hit).count();
        let status = if !self.scanning || scan.profile.is_some() {
            "Ready".into()
        } else if covered == SECTORS {
            "Release stick".into()
        } else {
            format!("{}% scanned", (covered * 100 + SECTORS / 2) / SECTORS)
        };
        let raw = self.points[stick];
        let corrected = self
            .profile(stick)
            .map(|profile| profile.map(raw))
            .unwrap_or_else(|| {
                if stick == 1 {
                    [
                        raw[0],
                        self.legacy
                            .as_ref()
                            .map_or(raw[1], |old| old.preview(raw[1])),
                    ]
                } else {
                    raw
                }
            });
        egui::Frame::new()
            .fill(PANEL)
            .stroke(Stroke::new(1.0_f32, EDGE))
            .corner_radius(2)
            .inner_margin(14)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(["Left stick", "Right stick"][stick])
                            .size(18.0)
                            .strong(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(status).monospace().small().color(MUTED));
                    });
                });
                ui.vertical_centered(|ui| {
                    let diameter = ui.available_width().clamp(80.0, 228.0);
                    let saved_range = (!self.scanning).then(|| self.profile(stick)).flatten();
                    let markers =
                        (self.slot.is_some() && self.play.is_none()).then_some((raw, corrected));
                    range::paint(ui, diameter, scan, saved_range, markers);
                });
            });
    }

    fn check_play(&mut self) {
        let Some(play) = &mut self.play else { return };
        for line in play.diagnostics.try_iter() {
            play.last_message = line;
        }
        let result = play.child.try_wait();
        match result {
            Ok(None) => return,
            Ok(Some(status)) if status.success() => self.notice = "Play stopped.".into(),
            Ok(Some(status)) => {
                // The error reader can finish after the process exits.
                for line in play.diagnostics.iter() {
                    play.last_message = line;
                }
                self.notice = format!("Play exited ({status}). {}", play.last_message);
            }
            Err(error) => {
                self.notice = format!("Could not check Play. {error}");
                return;
            }
        }
        self.play = None;
        self.slot = None;
        self.next_poll = Instant::now();
    }

    #[cfg(feature = "bundled-drivers")]
    fn start_setup(&mut self, resume_play: bool) {
        use std::os::windows::process::CommandExt;
        let (sender, receiver) = channel();
        self.setup = DriverSetup::Installing {
            result: receiver,
            resume_play,
        };
        self.notice.clear();
        std::thread::spawn(move || {
            let result = std::env::current_exe()
                .and_then(|exe| {
                    Command::new(exe)
                        .arg("--setup-drivers")
                        .creation_flags(0x08000000)
                        .output()
                })
                .map_err(|error| error.to_string())
                .and_then(|output| {
                    if output.status.success() {
                        Ok(())
                    } else {
                        let reason = String::from_utf8_lossy(&output.stderr).trim().to_owned();
                        Err(if reason.is_empty() {
                            format!("Driver setup exited with {}.", output.status)
                        } else {
                            reason
                        })
                    }
                });
            let _ = sender.send(result);
        });
    }

    #[cfg(feature = "bundled-drivers")]
    fn setup_in_progress(&mut self, context: &egui::Context) -> bool {
        use std::sync::mpsc::TryRecvError;
        let DriverSetup::Installing {
            result,
            resume_play,
        } = &self.setup
        else {
            return matches!(self.setup, DriverSetup::Offer(_));
        };
        let resume_play = *resume_play;
        let outcome = match result.try_recv() {
            Err(TryRecvError::Empty) => return true,
            Err(TryRecvError::Disconnected) => {
                Err("The driver setup worker exited unexpectedly.".into())
            }
            Ok(outcome) => outcome,
        };
        self.setup = DriverSetup::Idle;
        let verified = outcome.and_then(|()| {
            let missing = crate::setup::missing_drivers()?;
            if missing.is_empty() {
                Ok(())
            } else {
                Err(format!(
                    "Setup finished, but Windows still needs {}.",
                    missing.join(" and ")
                ))
            }
        });
        match verified {
            Ok(()) if resume_play && self.can_start() => self.launch_play(),
            Ok(()) => self.notice = "Windows has registered both controller drivers.".into(),
            Err(reason) => {
                self.notice = reason;
                if self.hidden && !self.quitting {
                    self.visibility(context, true);
                }
            }
        }
        false
    }

    fn can_start(&self) -> bool {
        self.saved.is_some() && !self.scanning && self.play.is_none() && !self.quitting
    }

    fn start_play(&mut self, context: &egui::Context) {
        if !self.can_start() {
            return;
        }
        #[cfg(feature = "bundled-drivers")]
        if !matches!(self.setup, DriverSetup::Idle) {
            return;
        }
        match crate::setup::missing_drivers() {
            Ok(missing) if missing.is_empty() => {
                self.launch_play();
                return;
            }
            Ok(missing) => {
                #[cfg(feature = "bundled-drivers")]
                {
                    self.setup = DriverSetup::Offer(missing);
                    self.notice.clear();
                }
                #[cfg(not(feature = "bundled-drivers"))]
                {
                    self.notice = format!(
                        "Play needs {}. Open the executable with bundled drivers to install them.",
                        missing.join(" and ")
                    );
                }
            }
            Err(reason) => self.notice = reason,
        }
        self.page = Page::Calibration;
        if self.hidden {
            self.visibility(context, true);
        }
    }

    fn launch_play(&mut self) {
        match Play::start() {
            Ok(play) => {
                self.page = Page::Calibration;
                self.play = Some(play);
                self.notice.clear();
            }
            Err(error) => self.notice = format!("Could not start Play. {error}"),
        }
    }

    fn visibility(&mut self, context: &egui::Context, show: bool) {
        self.hidden = !show;
        #[cfg(feature = "bundled-drivers")]
        if !show && matches!(self.setup, DriverSetup::Offer(_)) {
            self.setup = DriverSetup::Idle;
        }
        context.send_viewport_cmd(ViewportCommand::Visible(show));
        if show {
            context.send_viewport_cmd(ViewportCommand::Minimized(false));
            context.send_viewport_cmd(ViewportCommand::Focus);
            self.slot = None;
            self.next_poll = Instant::now();
        }
    }

    fn quit(&mut self) {
        self.quitting = true;
        #[cfg(feature = "bundled-drivers")]
        if matches!(self.setup, DriverSetup::Offer(_)) {
            self.setup = DriverSetup::Idle;
        }
        if let Some(play) = &mut self.play {
            play.stop();
        }
    }

    fn tray_actions(&mut self, context: &egui::Context, busy: bool) {
        while let Some(action) = self.tray.as_ref().and_then(Tray::try_recv) {
            match action {
                Action::Open => {
                    self.page = Page::Calibration;
                    self.visibility(context, true);
                }
                Action::StartPlay if !busy => self.start_play(context),
                Action::StopPlay => {
                    if let Some(play) = &mut self.play {
                        play.stop();
                    }
                }
                Action::Quit => self.quit(),
                _ => {}
            }
        }
        let enabled = !busy
            && !self.quitting
            && self
                .play
                .as_ref()
                .map_or_else(|| self.can_start(), |play| !play.stopping);
        if let Some(tray) = &mut self.tray {
            tray.set_play(self.play.is_some(), enabled);
        }
    }

    fn header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("XBOX CONTROLLER")
                    .monospace()
                    .size(25.0)
                    .color(GREEN)
                    .strong(),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let menu = egui::menu::menu_custom_button(
                    ui,
                    control("").min_size(egui::vec2(32.0, 32.0)),
                    |ui| {
                        ui.spacing_mut().button_padding = egui::vec2(12.0, 6.0);
                        #[cfg(feature = "bundled-drivers")]
                        if ui
                            .add_enabled(
                                self.play.is_none() && matches!(self.setup, DriverSetup::Idle),
                                control("Driver setup"),
                            )
                            .clicked()
                        {
                            ui.close_menu();
                            self.start_setup(false);
                        }
                        if self.tray.is_some() && ui.add(control("Hide to tray")).clicked() {
                            ui.close_menu();
                            self.visibility(ui.ctx(), false);
                        }
                        if ui.add(control("Quit")).clicked() {
                            ui.close_menu();
                            self.quit();
                        }
                    },
                );
                gear(ui, menu.response);
            });
        });
    }

    fn panel(&mut self, ui: &mut egui::Ui, busy: bool) {
        self.header(ui);
        #[cfg(feature = "bundled-drivers")]
        if let DriverSetup::Offer(missing) = &self.setup {
            ui.heading("Set up Play");
            ui.label(format!("Play needs {} on this PC.", missing.join(" and ")));
            ui.label("Windows will ask for administrator approval to install the missing drivers.");
            ui.horizontal(|ui| {
                if ui.add(control("Install and play")).clicked() {
                    self.start_setup(true);
                }
                if ui.add(control("Cancel")).clicked() {
                    self.setup = DriverSetup::Idle;
                }
            });
            return;
        }
        ui.horizontal(|ui| {
            if ui
                .add(control("Calibration").selected(self.page == Page::Calibration))
                .clicked()
            {
                self.page = Page::Calibration;
            }
            ui.add_enabled_ui(!busy && self.play.is_none(), |ui| {
                if ui
                    .add(control("Controller tester").selected(self.page == Page::Tester))
                    .clicked()
                {
                    self.page = Page::Tester;
                }
            });
        });
        ui.add_space(2.0);
        if self.page == Page::Tester && !busy {
            self.tester.show(ui, self.last_pad);
            if !self.notice.is_empty() {
                ui.label(&self.notice);
            }
            return;
        }
        let prompt = if busy {
            "Windows is checking the controller drivers."
        } else if let Some(play) = &self.play {
            if play.stopping {
                "Stopping Play…"
            } else if play.last_message.is_empty() {
                "Starting Play…"
            } else {
                &play.last_message
            }
        } else if self.slot.is_none() {
            "Turn on your controller to check its calibration."
        } else if !self.scanning {
            "Move either stick to compare physical and calibrated input."
        } else if self.complete() {
            "Try both sticks, then press A to save."
        } else {
            "Circle each stick along its outer rim, then let go."
        };
        ui.label(RichText::new(prompt).color(MUTED));
        ui.add_space(7.0);
        ui.columns(2, |columns| {
            for (stick, column) in columns.iter_mut().enumerate() {
                self.stick_view(column, stick);
            }
        });
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            legend(ui, "Measured range", 0);
            legend(ui, "Physical position", 1);
            legend(ui, "Calibrated position", 2);
        });
        ui.add_space(6.0);
        ui.separator();
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if let Some(play) = &mut self.play {
                if ui
                    .add_enabled(!play.stopping, control("Stop Play"))
                    .clicked()
                {
                    play.stop();
                }
                if self.tray.is_some() && ui.add(control("Hide to tray")).clicked() {
                    self.visibility(ui.ctx(), false);
                }
            } else if self.scanning {
                if ui
                    .add_enabled(!busy && self.complete(), control("Save (A)"))
                    .clicked()
                {
                    self.save_or_report();
                }
                if ui.add_enabled(!busy, control("Start over (B)")).clicked() {
                    self.reset();
                }
            } else {
                if ui
                    .add_enabled(!busy && self.slot.is_some(), control("Start Play"))
                    .clicked()
                {
                    self.start_play(ui.ctx());
                }
                if ui
                    .add_enabled(!busy && self.slot.is_some(), control("Recalibrate (B)"))
                    .clicked()
                {
                    self.reset();
                }
            }
        });
        if !self.notice.is_empty() {
            ui.label(&self.notice);
        }
    }
}

fn legend(ui: &mut egui::Ui, name: &str, symbol: u8) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        let (rect, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
        match symbol {
            0 => {
                ui.painter().rect(
                    rect.shrink(1.5),
                    2,
                    AMBER.gamma_multiply(0.3),
                    Stroke::new(1.0_f32, AMBER),
                    egui::StrokeKind::Inside,
                );
            }
            1 => {
                ui.painter()
                    .circle_stroke(rect.center(), 5.0, Stroke::new(1.7_f32, AMBER));
            }
            _ => {
                ui.painter().circle_filled(rect.center(), 4.0, GREEN);
            }
        }
        ui.label(RichText::new(name).color(MUTED));
    });
}

impl eframe::App for Window {
    fn update(&mut self, context: &egui::Context, _frame: &mut eframe::Frame) {
        self.check_play();
        #[cfg(feature = "bundled-drivers")]
        let busy = self.setup_in_progress(context);
        #[cfg(not(feature = "bundled-drivers"))]
        let busy = false;
        self.tray_actions(context, busy);
        if self.quitting {
            if self.play.is_none() && !busy {
                context.send_viewport_cmd(ViewportCommand::Close);
            }
        } else if self.tray.is_some() && context.input(|input| input.viewport().close_requested()) {
            context.send_viewport_cmd(ViewportCommand::CancelClose);
            self.visibility(context, false);
        }
        if self.hidden && !self.quitting && self.notice.starts_with("Play exited") {
            self.visibility(context, true);
        }
        if let Some(tray) = &mut self.tray {
            tray.set_background_work(self.hidden && (self.play.is_some() || busy || self.quitting));
        }
        if !self.hidden {
            if self.play.is_none() && !self.quitting && !busy {
                self.poll();
            }
            let frame = egui::Frame::new().fill(INK).inner_margin(18);
            egui::CentralPanel::default()
                .frame(frame)
                .show(context, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| self.panel(ui, busy));
                });
        }
        let interval = if self.hidden {
            500
        } else if self.play.is_some() || busy {
            150
        } else {
            16
        };
        context.request_repaint_after(Duration::from_millis(interval));
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        if let Some(play) = &mut self.play {
            play.stop();
        }
    }
}

pub fn run() -> Result<(), String> {
    if tray::reopen_existing() {
        return Ok(());
    }
    let folder = crate::profile::folder()?;
    fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_icon(egui::IconData {
                rgba: crate::icon::rgba(64),
                width: 64,
                height: 64,
            })
            .with_inner_size(initial_size())
            .with_min_inner_size([530.0, 430.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Xbox Stick Calibration",
        options,
        Box::new(move |creation| {
            theme(&creation.egui_ctx);
            let tray = creation
                .window_handle()
                .ok()
                .and_then(|handle| match handle.as_raw() {
                    RawWindowHandle::Win32(window) => Some(window.hwnd.get()),
                    _ => None,
                })
                .ok_or_else(|| "Windows did not supply a window handle.".to_owned())
                .and_then(|hwnd| Tray::new(creation.egui_ctx.clone(), hwnd));
            Ok(Box::new(Window::new(folder, tray)))
        }),
    )
    .map_err(|error| error.to_string())
}

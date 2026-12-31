#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio_win;
mod input_win;
mod memory_win;
mod net;
mod state;
mod stream;

use eframe::egui;
use qrcode::{Color as QrColor, QrCode};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use audio_win::run_audio_server;
use input_win::InputController;
use memory_win::{physics_and_memory_loop, MemoryBridge};
use net::{run_discovery_beacon, run_http_server, run_tcp_sensor_server, run_udp_sensor_loop};
use state::{AppState, SharedState, APP_VERSION_NAME};
use stream::StreamController;

const LOGO_PNG: &[u8] = include_bytes!("../../assets/Denz_logo.png");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NavTab {
    Overview,
    Games,
    Phone,
    Videos,
    Settings,
}

struct DenzApp {
    state: SharedState,
    input: Arc<InputController>,
    mem: Arc<MemoryBridge>,
    stream: Arc<StreamController>,
    local_ip: String,
    qr_tex: Option<egui::TextureHandle>,
    qr_ip: String,
    logo_tex: Option<egui::TextureHandle>,
    active_tab: NavTab,
    tab_anim_start: Instant,
    video_list: Vec<(String, PathBuf, u64)>,
    last_video_scan: Instant,
    last_video_dir: String,
    selected_video: Option<PathBuf>,
    thumb_path: Option<PathBuf>,
    thumb_tex: Option<egui::TextureHandle>,
    rec_started_at: Option<Instant>,
}

fn detect_lan_ip() -> String {
    if let Ok(sock) = std::net::UdpSocket::bind("0.0.0.0:0") {
        if sock.connect("8.8.8.8:80").is_ok() {
            if let Ok(addr) = sock.local_addr() {
                return addr.ip().to_string();
            }
        }
    }
    local_ip_address::local_ip()
        .map(|ip| ip.to_string())
        .unwrap_or_else(|_| "127.0.0.1".to_string())
}

fn now_epoch_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

impl DenzApp {
    fn new(
        state: SharedState,
        input: Arc<InputController>,
        mem: Arc<MemoryBridge>,
        stream: Arc<StreamController>,
    ) -> Self {
        let local_ip = detect_lan_ip();
        Self {
            state,
            input,
            mem,
            stream,
            local_ip,
            qr_tex: None,
            qr_ip: String::new(),
            logo_tex: None,
            active_tab: NavTab::Overview,
            tab_anim_start: Instant::now() - Duration::from_secs(1),
            video_list: Vec::new(),
            last_video_scan: Instant::now() - Duration::from_secs(10),
            last_video_dir: String::new(),
            selected_video: None,
            thumb_path: None,
            thumb_tex: None,
            rec_started_at: None,
        }
    }

    fn ensure_video_thumbnail(&mut self, ctx: &egui::Context, path: &PathBuf) {
        if self.thumb_path.as_ref() == Some(path) {
            return;
        }
        self.thumb_path = Some(path.clone());
        self.thumb_tex = None;
        if let Some(png_bytes) = StreamController::extract_thumbnail_png(path) {
            if let Ok(img) = image::load_from_memory(&png_bytes) {
                let rgba = img.to_rgba8();
                let size = [rgba.width() as usize, rgba.height() as usize];
                let color_img = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
                self.thumb_tex = Some(ctx.load_texture("vid_thumb", color_img, egui::TextureOptions::LINEAR));
            }
        }
    }

    fn refresh_video_list(&mut self, dir: &str) {
        let mut items: Vec<(String, PathBuf, u64, SystemTime)> = Vec::new();
        if let Ok(entries) = std::fs::read_dir(dir) {
            for e in entries.flatten() {
                let p = e.path();
                if p.is_file() {
                    let is_vid = p
                        .extension()
                        .and_then(|s| s.to_str())
                        .map(|ext| matches!(ext.to_ascii_lowercase().as_str(), "mp4" | "mkv" | "mov" | "avi"))
                        .unwrap_or(false);
                    if is_vid {
                        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("video.mp4").to_string();
                        let meta = e.metadata().ok();
                        let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
                        let mtime = meta.and_then(|m| m.modified().ok()).unwrap_or(UNIX_EPOCH);
                        items.push((name, p, size, mtime));
                    }
                }
            }
        }
        items.sort_by(|a, b| b.3.cmp(&a.3));
        self.video_list = items.into_iter().map(|(n, p, s, _)| (n, p, s)).collect();
        self.last_video_scan = Instant::now();
        self.last_video_dir = dir.to_string();
    }

    fn ensure_logo_texture(&mut self, ctx: &egui::Context) {
        if self.logo_tex.is_some() {
            return;
        }
        if let Ok(img) = image::load_from_memory(LOGO_PNG) {
            let rgba = img.to_rgba8();
            let size = [rgba.width() as usize, rgba.height() as usize];
            let color_img = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
            self.logo_tex = Some(ctx.load_texture("denz_logo", color_img, egui::TextureOptions::LINEAR));
        }
    }

    fn ensure_qr_texture(&mut self, ctx: &egui::Context) {
        if self.qr_tex.is_some() && self.qr_ip == self.local_ip {
            return;
        }
        let url = format!("http://{}:5000", self.local_ip);
        if let Ok(code) = QrCode::new(url.as_bytes()) {
            let w = code.width();
            let scale = 4usize;
            let border = 2usize;
            let img_w = (w + border * 2) * scale;
            let mut pixels = vec![egui::Color32::WHITE; img_w * img_w];
            for y in 0..w {
                for x in 0..w {
                    if code[(x, y)] == QrColor::Dark {
                        for sy in 0..scale {
                            for sx in 0..scale {
                                let px = (x + border) * scale + sx;
                                let py = (y + border) * scale + sy;
                                pixels[py * img_w + px] = egui::Color32::BLACK;
                            }
                        }
                    }
                }
            }
            let image = egui::ColorImage {
                size: [img_w, img_w],
                pixels,
            };
            self.qr_tex = Some(ctx.load_texture("qr_ip", image, egui::TextureOptions::NEAREST));
            self.qr_ip = self.local_ip.clone();
        }
    }

    fn pill_button_tinted(
        ui: &mut egui::Ui,
        label: &str,
        active: bool,
        active_fill: egui::Color32,
        active_text: egui::Color32,
    ) -> egui::Response {
        let anim_t = ui.ctx().animate_bool_with_time(ui.id().with(label), active, 0.16);
        let idle_fill = egui::Color32::from_rgb(36, 36, 40);
        let fill = egui::Color32::from_rgb(
            (idle_fill.r() as f32 + (active_fill.r() as f32 - idle_fill.r() as f32) * anim_t) as u8,
            (idle_fill.g() as f32 + (active_fill.g() as f32 - idle_fill.g() as f32) * anim_t) as u8,
            (idle_fill.b() as f32 + (active_fill.b() as f32 - idle_fill.b() as f32) * anim_t) as u8,
        );
        let text_col = if anim_t > 0.5 {
            active_text
        } else {
            egui::Color32::from_rgb(229, 229, 234)
        };
        let stroke = if active {
            egui::Stroke::new(1.0_f32, active_fill)
        } else {
            egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(56, 56, 62))
        };
        let btn = egui::Button::new(egui::RichText::new(label).color(text_col).strong().size(11.0))
            .fill(fill)
            .stroke(stroke)
            .rounding(10.0)
            .wrap_mode(egui::TextWrapMode::Extend);
        ui.add(btn)
    }

    fn pill_button(ui: &mut egui::Ui, label: &str, active: bool) -> egui::Response {
        Self::pill_button_tinted(
            ui,
            label,
            active,
            egui::Color32::from_rgb(10, 132, 255),
            egui::Color32::WHITE,
        )
    }

    fn draw_dot(ui: &mut egui::Ui, radius: f32, col: egui::Color32, filled: bool) {
        let size = egui::vec2(radius * 2.4, radius * 2.4);
        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        let center = rect.center();
        if filled {
            ui.painter().circle_filled(center, radius, col);
        } else {
            ui.painter().circle_stroke(center, radius, egui::Stroke::new(1.4_f32, col));
        }
    }

    fn status_row(ui: &mut egui::Ui, key: &str, val: &str, dot_col: Option<egui::Color32>) {
        egui::Frame::none()
            .fill(egui::Color32::from_rgb(28, 28, 32))
            .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(44, 44, 50)))
            .rounding(10.0)
            .inner_margin(egui::Margin::symmetric(12.0, 9.0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(key)
                            .color(egui::Color32::from_rgb(142, 142, 147))
                            .size(12.0),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if let Some(c) = dot_col {
                            Self::draw_dot(ui, 2.5, c, true);
                        }
                        ui.label(
                            egui::RichText::new(val)
                                .color(egui::Color32::from_rgb(242, 242, 247))
                                .strong()
                                .size(12.0),
                        );
                    });
                });
            });
        ui.add_space(6.0);
    }

    fn section_card(ui: &mut egui::Ui, title: &str, add_contents: impl FnOnce(&mut egui::Ui)) {
        egui::Frame::none()
            .fill(egui::Color32::from_rgb(24, 24, 28))
            .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(44, 44, 50)))
            .rounding(14.0)
            .inner_margin(egui::Margin::same(16.0))
            .show(ui, |ui| {
                ui.label(
                    egui::RichText::new(title)
                        .color(egui::Color32::from_rgb(242, 242, 247))
                        .strong()
                        .size(13.5),
                );
                ui.add_space(10.0);
                add_contents(ui);
            });
        ui.add_space(12.0);
    }

    fn step_row(ui: &mut egui::Ui, num: &str, title: &str, subtitle: &str, done: bool) {
        ui.horizontal(|ui| {
            let badge_fill = if done {
                egui::Color32::from_rgb(52, 199, 89)
            } else {
                egui::Color32::from_rgb(32, 32, 38)
            };
            let badge_txt = if done {
                egui::Color32::BLACK
            } else {
                egui::Color32::from_rgb(175, 175, 185)
            };
            egui::Frame::none()
                .fill(badge_fill)
                .rounding(11.0)
                .inner_margin(egui::Margin::symmetric(7.0, 3.0))
                .show(ui, |ui| {
                    ui.label(
                        egui::RichText::new(if done { "OK" } else { num })
                            .color(badge_txt)
                            .strong()
                            .size(10.0),
                    );
                });
            ui.add_space(8.0);
            ui.vertical(|ui| {
                ui.label(egui::RichText::new(title).color(egui::Color32::WHITE).strong().size(12.5));
                ui.label(
                    egui::RichText::new(subtitle)
                        .color(egui::Color32::from_rgb(135, 135, 145))
                        .size(11.0),
                );
            });
        });
        ui.add_space(8.0);
        ui.separator();
        ui.add_space(8.0);
    }
}

impl eframe::App for DenzApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let anim_elapsed = self.tab_anim_start.elapsed().as_secs_f32();
        let snap_rec = self.state.lock().unwrap().recording;
        if snap_rec || anim_elapsed < 0.25 {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        self.ensure_qr_texture(ctx);
        self.ensure_logo_texture(ctx);

        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = egui::Color32::from_rgb(14, 14, 16);
        visuals.window_fill = egui::Color32::from_rgb(20, 20, 23);
        visuals.widgets.noninteractive.bg_stroke =
            egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(44, 44, 48));
        visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(52, 52, 58);
        visuals.widgets.active.bg_fill = egui::Color32::from_rgb(10, 132, 255);
        visuals.selection.bg_fill = egui::Color32::from_rgb(10, 132, 255);
        ctx.set_visuals(visuals);
        ctx.style_mut(|s| {
            s.spacing.item_spacing = egui::vec2(8.0, 8.0);
            s.spacing.button_padding = egui::vec2(12.0, 6.0);
            s.spacing.slider_width = 180.0;
        });

        let snap = self.state.lock().unwrap().snapshot();
        let (hud_txt, cam_txt, cam_rot_txt, usb_txt, last_sensor_time) = {
            let st = self.state.lock().unwrap();
            (
                st.hud_status_text.clone(),
                st.cam_ram_status_text.clone(),
                st.cam_rot_status_text.clone(),
                st.usb_status_text.clone(),
                st.last_sensor_time,
            )
        };
        let phone_live = (now_epoch_secs() - last_sensor_time) < 3.0;

        // Bottom Status Bar
        egui::TopBottomPanel::bottom("status_footer")
            .frame(
                egui::Frame::none()
                    .fill(egui::Color32::from_rgb(11, 11, 14))
                    .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(28, 28, 34)))
                    .inner_margin(egui::Margin::symmetric(14.0, 6.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    Self::draw_dot(ui, 2.5, egui::Color32::from_rgb(48, 209, 88), true);
                    ui.label(
                        egui::RichText::new(format!("DENZ Studio v{APP_VERSION_NAME} running"))
                            .color(egui::Color32::from_rgb(155, 155, 165))
                            .size(10.5),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            egui::RichText::new(format!(
                                "ENC: {}  •  PAD: {}  •  AUD: WASAPI :5008",
                                StreamController::encoder_label(),
                                if self.input.xbox_ready { "ViGEm 360" } else { "No ViGEm" }
                            ))
                            .color(egui::Color32::from_rgb(120, 120, 130))
                            .monospace()
                            .size(10.0),
                        );
                    });
                });
            });

        // Left Navigation Rail
        egui::SidePanel::left("nav_rail")
            .resizable(false)
            .exact_width(96.0)
            .frame(
                egui::Frame::none()
                    .fill(egui::Color32::from_rgb(20, 20, 23))
                    .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(38, 38, 44)))
                    .inner_margin(egui::Margin::symmetric(8.0, 16.0)),
            )
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    if let Some(ref tex) = self.logo_tex {
                        ui.add(egui::Image::new((tex.id(), egui::vec2(40.0, 40.0))).rounding(8.0));
                    } else {
                        egui::Frame::none()
                            .fill(egui::Color32::WHITE)
                            .rounding(8.0)
                            .inner_margin(egui::Margin::symmetric(10.0, 6.0))
                            .show(ui, |ui| {
                                ui.label(
                                    egui::RichText::new("DZ")
                                        .color(egui::Color32::BLACK)
                                        .strong()
                                        .size(13.0),
                                );
                            });
                    }
                    ui.add_space(16.0);

                    for (tab, label) in [
                        (NavTab::Overview, "Overview"),
                        (NavTab::Games, "Games"),
                        (NavTab::Phone, "Phone"),
                        (NavTab::Videos, "Videos"),
                        (NavTab::Settings, "Settings"),
                    ] {
                        let active = self.active_tab == tab;
                        let nav_t = ui.ctx().animate_bool_with_time(
                            ui.make_persistent_id(("nav", label)),
                            active,
                            0.18,
                        );
                        let fill = egui::Color32::from_rgba_unmultiplied(10, 132, 255, (nav_t * 255.0) as u8);
                        let col = if nav_t > 0.45 {
                            egui::Color32::WHITE
                        } else {
                            egui::Color32::from_rgb(152, 152, 157)
                        };
                        let btn = egui::Button::new(egui::RichText::new(label).color(col).strong().size(11.5))
                            .fill(fill)
                            .min_size(egui::vec2(80.0, 36.0))
                            .rounding(10.0)
                            .wrap_mode(egui::TextWrapMode::Extend);
                        if ui.add(btn).clicked() && !active {
                            self.active_tab = tab;
                            self.tab_anim_start = Instant::now();
                        }
                        ui.add_space(4.0);
                    }
                });

                ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| {
                    let quit_btn = egui::Button::new(
                        egui::RichText::new("Quit")
                            .color(egui::Color32::from_rgb(150, 150, 160))
                            .size(11.0),
                    )
                    .fill(egui::Color32::TRANSPARENT)
                    .min_size(egui::vec2(62.0, 30.0))
                    .rounding(8.0);
                    if ui.add(quit_btn).clicked() {
                        self.state.lock().unwrap().running = false;
                        self.stream.stop_all(&self.state);
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
            });

        // Center-Left Live Status & Quick Controls Column
        egui::SidePanel::left("live_sidebar")
            .resizable(false)
            .exact_width(280.0)
            .frame(
                egui::Frame::none()
                    .fill(egui::Color32::from_rgb(17, 17, 20))
                    .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(38, 38, 44)))
                    .inner_margin(egui::Margin::same(16.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("DENZ Studio")
                            .color(egui::Color32::WHITE)
                            .strong()
                            .size(14.0),
                    );
                    ui.label(
                        egui::RichText::new(format!("v{APP_VERSION_NAME}"))
                            .color(egui::Color32::from_rgb(120, 120, 130))
                            .size(11.0),
                    );
                });
                ui.add_space(10.0);

                // Active Game Banner
                egui::Frame::none()
                    .fill(egui::Color32::from_rgb(18, 18, 22))
                    .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(36, 36, 44)))
                    .rounding(10.0)
                    .inner_margin(egui::Margin::same(10.0))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let dot = if snap.fh6_connected || snap.game_profile == "GENERIC" {
                                egui::Color32::from_rgb(52, 199, 89)
                            } else {
                                egui::Color32::from_rgb(255, 159, 10)
                            };
                            Self::draw_dot(ui, 3.0, dot, true);
                            ui.vertical(|ui| {
                                ui.label(
                                    egui::RichText::new(if snap.fh6_connected {
                                        format!("{} Linked", snap.game_profile)
                                    } else if snap.game_profile == "GENERIC" {
                                        "Generic Mode Ready".to_string()
                                    } else {
                                        format!("Waiting for {}", snap.game_profile)
                                    })
                                    .color(egui::Color32::WHITE)
                                    .strong()
                                    .size(12.5),
                                );
                                ui.label(
                                    egui::RichText::new(if snap.opentrack_enabled {
                                        "OpenTrack 6DoF (:4242)"
                                    } else {
                                        "ViGEm + Mouse + RAM"
                                    })
                                    .color(egui::Color32::from_rgb(135, 135, 145))
                                    .size(10.5),
                                );
                            });
                        });
                    });
                ui.add_space(10.0);

                Self::status_row(
                    ui,
                    "Phone",
                    if phone_live { "Connected" } else { "Listening" },
                    Some(if phone_live {
                        egui::Color32::from_rgb(52, 199, 89)
                    } else {
                        egui::Color32::from_rgb(255, 159, 10)
                    }),
                );
                Self::status_row(
                    ui,
                    "Stream",
                    &format!("{} @ {}", snap.stream_res, snap.stream_fps),
                    Some(if snap.stream_enabled {
                        egui::Color32::from_rgb(52, 199, 89)
                    } else {
                        egui::Color32::from_rgb(120, 120, 130)
                    }),
                );
                Self::status_row(ui, "Walk", &snap.walk_source, None);
                Self::status_row(ui, "Shot", &snap.shoot_preset, None);

                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new("Camera mode")
                        .color(egui::Color32::from_rgb(145, 145, 155))
                        .size(11.0),
                );
                ui.add_space(6.0);
                ui.columns(3, |cols| {
                    for (i, p) in ["CAR", "FREE", "CHASE"].iter().enumerate() {
                        if cols[i].add_sized([74.0, 30.0], Self::pill_btn_widget(p, snap.cam_preset == *p)).clicked() {
                            self.input.apply_camera_preset(&self.state, p);
                        }
                    }
                });
                ui.add_space(5.0);
                ui.columns(3, |cols| {
                    for (i, p) in ["DRONE", "HEAD", "PASSENGER"].iter().enumerate() {
                        let lbl = if *p == "PASSENGER" { "PASS" } else { *p };
                        if cols[i].add_sized([74.0, 30.0], Self::pill_btn_widget(lbl, snap.cam_preset == *p)).clicked() {
                            self.input.apply_camera_preset(&self.state, p);
                        }
                    }
                });

                ui.add_space(10.0);
                ui.columns(2, |cols| {
                    if cols[0].add_sized([114.0, 32.0], Self::pill_btn_widget("Recenter", false)).clicked() {
                        {
                            let mut s = self.state.lock().unwrap();
                            s.smooth_yaw = 0.0;
                            s.smooth_pitch = 0.0;
                            s.ot_pose = [0.0; 6];
                        }
                        self.input.recenter_sticks();
                    }
                    let live_lbl = if snap.stream_enabled { "Stream: ON" } else { "Stream: OFF" };
                    if cols[1].add_sized([114.0, 32.0], Self::pill_btn_widget(live_lbl, snap.stream_enabled)).clicked() {
                        self.state.lock().unwrap().stream_enabled = !snap.stream_enabled;
                    }
                });
                ui.add_space(6.0);
                let pulse = if snap.recording {
                    ((now_epoch_secs() * 5.0).sin() * 0.5 + 0.5) as f32
                } else {
                    1.0
                };
                let rec_col = egui::Color32::from_rgba_unmultiplied(
                    255,
                    69,
                    58,
                    (120.0 + pulse * 135.0) as u8,
                );
                let rec_btn = egui::Button::new(
                    egui::RichText::new(if snap.recording { "Stop Recording" } else { "Record on PC" })
                        .color(if snap.recording { egui::Color32::WHITE } else { rec_col })
                        .strong()
                        .size(11.5),
                )
                .fill(if snap.recording {
                    rec_col
                } else {
                    egui::Color32::from_rgb(28, 28, 32)
                })
                .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(48, 48, 56)))
                .min_size(egui::vec2(246.0, 36.0))
                .rounding(10.0);
                if ui.add(rec_btn).clicked() {
                    self.stream.toggle_pc_recording(&self.state);
                }
            });

        // Right Main Workspace (smooth Apple cubic ease-out entrance on tab switch)
        let t_raw = (anim_elapsed / 0.20).clamp(0.0, 1.0);
        let ease = 1.0 - (1.0 - t_raw).powi(3);
        let slide_y = (1.0 - ease) * 12.0;

        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(egui::Color32::from_rgb(12, 12, 14)).inner_margin(26.0))
            .show(ctx, |ui| {
                if slide_y > 0.2 {
                    ui.add_space(slide_y);
                }
                egui::ScrollArea::vertical().show(ui, |ui| match self.active_tab {
                    NavTab::Overview => {
                        ui.label(
                            egui::RichText::new("Set up your next shot")
                                .color(egui::Color32::WHITE)
                                .strong()
                                .size(22.0),
                        );
                        ui.add_space(16.0);

                        Self::step_row(
                            ui,
                            "1",
                            "Launch your game",
                            &format!("Active profile: {} (switch in Games tab)", snap.game_profile),
                            snap.fh6_connected || snap.game_profile == "GENERIC",
                        );
                        Self::step_row(
                            ui,
                            "2",
                            "Connect your phone",
                            &format!("Auto-discovery on :5010 or http://{}:5000 (Phone tab)", self.local_ip),
                            phone_live,
                        );
                        Self::step_row(
                            ui,
                            "3",
                            "Start filming",
                            "Move phone for 6DoF/gyro, pinch to zoom, tap shutter to record",
                            phone_live && snap.stream_enabled,
                        );

                        ui.add_space(8.0);
                        ui.columns(2, |cols| {
                            Self::section_card(&mut cols[0], "Shooting Presets", |ui| {
                                ui.horizontal(|ui| {
                                    for sp in ["CINEMATIC", "DRIFT", "HANDHELD"] {
                                        if Self::pill_button(ui, sp, snap.shoot_preset == sp).clicked() {
                                            let mut st = self.state.lock().unwrap();
                                            st.shoot_preset = sp.to_string();
                                            match sp {
                                                "CINEMATIC" => {
                                                    st.gyro_sensitivity = 4.2;
                                                    st.gyro_smoothing = 0.48;
                                                    st.steady_mode = true;
                                                    st.roll_mode = false;
                                                }
                                                "DRIFT" => {
                                                    st.gyro_sensitivity = 8.4;
                                                    st.gyro_smoothing = 0.08;
                                                    st.steady_mode = false;
                                                    st.track_mode = true;
                                                }
                                                _ => {
                                                    st.gyro_sensitivity = 6.0;
                                                    st.gyro_smoothing = 0.05;
                                                    st.steady_mode = false;
                                                    st.roll_mode = true;
                                                }
                                            }
                                        }
                                    }
                                });
                            });

                            Self::section_card(&mut cols[0], "Motion feel", |ui| {
                                let mut st = self.state.lock().unwrap();
                                let w = (ui.available_width() - 68.0).max(90.0);
                                ui.spacing_mut().slider_width = w;
                                ui.label(egui::RichText::new("Gyro Sensitivity").color(egui::Color32::from_rgb(174, 174, 178)).size(11.0));
                                ui.add(egui::Slider::new(&mut st.gyro_sensitivity, 0.5..=25.0).trailing_fill(true));
                                ui.add_space(4.0);
                                ui.label(egui::RichText::new("Gyro Smoothing").color(egui::Color32::from_rgb(174, 174, 178)).size(11.0));
                                ui.add(egui::Slider::new(&mut st.gyro_smoothing, 0.0..=0.85).trailing_fill(true));
                                ui.add_space(4.0);
                                ui.label(egui::RichText::new("Track Orbit Speed").color(egui::Color32::from_rgb(174, 174, 178)).size(11.0));
                                ui.add(egui::Slider::new(&mut st.track_strength, 0.5..=6.0).trailing_fill(true));
                            });

                            Self::section_card(&mut cols[1], "Quick Pair (QR)", |ui| {
                                ui.vertical_centered(|ui| {
                                    if let Some(ref tex) = self.qr_tex {
                                        ui.add(egui::Image::new((tex.id(), egui::vec2(160.0, 160.0))).rounding(8.0));
                                    }
                                    ui.add_space(8.0);
                                    ui.label(
                                        egui::RichText::new(format!("http://{}:5000", self.local_ip))
                                            .monospace()
                                            .color(egui::Color32::WHITE)
                                            .size(11.0),
                                    );
                                    ui.label(
                                        egui::RichText::new("Auto-discovery active on :5010")
                                            .color(egui::Color32::from_rgb(52, 199, 89))
                                            .size(10.0),
                                    );
                                });
                            });
                        });
                    }
                    NavTab::Games => {
                        ui.label(egui::RichText::new("Your games").color(egui::Color32::WHITE).strong().size(22.0));
                        ui.label(
                            egui::RichText::new("Pick a game profile, then connect your phone.")
                                .color(egui::Color32::from_rgb(135, 135, 145))
                                .size(11.5),
                        );
                        ui.add_space(12.0);

                        ui.columns(4, |cols| {
                            for (i, (code, name, tag)) in [
                                ("FH6", "Forza Horizon 6", "ViGEm + RAM"),
                                ("ASSETTO_CORSA", "Assetto Corsa", "OpenTrack 6DoF"),
                                ("BUS_SIM", "Bus Simulator", "OpenTrack 6DoF"),
                                ("GENERIC", "Generic Game", "Any Window"),
                            ]
                            .iter()
                            .enumerate()
                            {
                                let selected = snap.game_profile == *code;
                                let border = if selected {
                                    egui::Color32::WHITE
                                } else {
                                    egui::Color32::from_rgb(38, 38, 46)
                                };
                                let fill = if selected {
                                    egui::Color32::from_rgb(24, 24, 30)
                                } else {
                                    egui::Color32::from_rgb(14, 14, 17)
                                };
                                let resp = egui::Frame::none()
                                    .fill(fill)
                                    .stroke(egui::Stroke::new(1.2_f32, border))
                                    .rounding(10.0)
                                    .inner_margin(egui::Margin::same(12.0))
                                    .show(&mut cols[i], |ui| {
                                        ui.set_min_height(64.0);
                                        ui.label(egui::RichText::new(*name).color(egui::Color32::WHITE).strong().size(12.5));
                                        ui.add_space(4.0);
                                        ui.horizontal(|ui| {
                                            let st_col = if selected {
                                                egui::Color32::from_rgb(48, 209, 88)
                                            } else {
                                                egui::Color32::from_rgb(135, 135, 145)
                                            };
                                            Self::draw_dot(ui, 2.5, st_col, selected);
                                            ui.label(
                                                egui::RichText::new(if selected { "Active" } else { "Ready" })
                                                    .color(st_col)
                                                    .size(10.5),
                                            );
                                        });
                                        ui.label(
                                            egui::RichText::new(*tag)
                                                .color(egui::Color32::from_rgb(115, 115, 125))
                                                .size(10.0),
                                        );
                                    })
                                    .response
                                    .interact(egui::Sense::click());
                                if resp.clicked() {
                                    let mut st = self.state.lock().unwrap();
                                    st.game_profile = (*code).to_string();
                                    st.opentrack_enabled = matches!(*code, "ASSETTO_CORSA" | "BUS_SIM");
                                    st.ot_pose = [0.0; 6];
                                    st.save_config();
                                }
                            }
                        });

                        ui.add_space(16.0);
                        let active_title = match snap.game_profile.as_str() {
                            "FH6" => "Forza Horizon 6",
                            "ASSETTO_CORSA" => "Assetto Corsa",
                            "BUS_SIM" => "Bus Simulator",
                            _ => "Generic Game",
                        };
                        ui.label(egui::RichText::new(active_title).color(egui::Color32::WHITE).strong().size(18.0));
                        ui.horizontal(|ui| {
                            let is_live = snap.fh6_connected || snap.game_profile == "GENERIC";
                            let live_col = if is_live {
                                egui::Color32::from_rgb(48, 209, 88)
                            } else {
                                egui::Color32::from_rgb(255, 159, 10)
                            };
                            Self::draw_dot(ui, 2.5, live_col, is_live);
                            ui.label(
                                egui::RichText::new(if is_live { "Ready / Linked" } else { "Waiting for game" })
                                    .color(live_col)
                                    .size(11.0),
                            );
                            ui.add_space(12.0);
                            Self::draw_dot(ui, 2.2, egui::Color32::from_rgb(48, 209, 88), true);
                            ui.label(egui::RichText::new("6DoF & Gyro").color(egui::Color32::from_rgb(160, 160, 170)).size(11.0));
                            Self::draw_dot(ui, 2.2, egui::Color32::from_rgb(48, 209, 88), true);
                            ui.label(egui::RichText::new("Pinch Zoom").color(egui::Color32::from_rgb(160, 160, 170)).size(11.0));
                            Self::draw_dot(ui, 2.2, egui::Color32::from_rgb(48, 209, 88), true);
                            ui.label(egui::RichText::new("Walk & Track").color(egui::Color32::from_rgb(160, 160, 170)).size(11.0));
                        });
                        ui.add_space(10.0);

                        Self::section_card(ui, "Output Mode", |ui| {
                            ui.horizontal(|ui| {
                                if Self::pill_button(ui, "OPENTRACK UDP (:4242)", snap.opentrack_enabled).clicked() {
                                    let mut st = self.state.lock().unwrap();
                                    st.opentrack_enabled = !st.opentrack_enabled;
                                    st.ot_pose = [0.0; 6];
                                    st.save_config();
                                }
                                ui.label(
                                    egui::RichText::new("Recommended for Assetto Corsa & Bus Simulator cockpit tracking")
                                        .color(egui::Color32::from_rgb(135, 135, 145))
                                        .size(11.0),
                                );
                            });
                        });

                        egui::CollapsingHeader::new(
                            egui::RichText::new("Advanced RAM hooks (FH6)")
                                .color(egui::Color32::WHITE)
                                .strong()
                                .size(13.0),
                        )
                        .default_open(false)
                        .show(ui, |ui| {
                            ui.add_space(6.0);
                            Self::section_card(ui, "02A • In-Game HUD Hook", |ui| {
                                ui.label(egui::RichText::new(hud_txt).monospace().size(10.5));
                                ui.add_space(6.0);
                                ui.horizontal(|ui| {
                                    if Self::pill_button(ui, "Step A (1.0)", false).clicked() {
                                        let m = Arc::clone(&self.mem);
                                        let s = Arc::clone(&self.state);
                                        std::thread::spawn(move || m.scan_hud_step(&s, 1.0));
                                    }
                                    if Self::pill_button(ui, "Step B (0.0)", false).clicked() {
                                        let m = Arc::clone(&self.mem);
                                        let s = Arc::clone(&self.state);
                                        std::thread::spawn(move || m.scan_hud_step(&s, 0.0));
                                    }
                                    if Self::pill_button(ui, "Reset", false).clicked() {
                                        self.mem.reset_hud_scan(&self.state);
                                    }
                                    if Self::pill_button(ui, "Toggle HUD", !snap.hud_visible).clicked() {
                                        self.mem.toggle_fh6_hud(&self.state);
                                    }
                                });
                            });

                            Self::section_card(ui, "02B • Camera Position RAM Hook (6DoF X/Y/Z)", |ui| {
                                ui.label(egui::RichText::new(cam_txt).monospace().size(10.5));
                                ui.add_space(6.0);
                                ui.horizontal(|ui| {
                                    if Self::pill_button(ui, "Step A (Init)", false).clicked() {
                                        let m = Arc::clone(&self.mem);
                                        let s = Arc::clone(&self.state);
                                        std::thread::spawn(move || m.scan_cam_step(&s, "init"));
                                    }
                                    if Self::pill_button(ui, "Step B (Flew Up)", false).clicked() {
                                        let m = Arc::clone(&self.mem);
                                        let s = Arc::clone(&self.state);
                                        std::thread::spawn(move || m.scan_cam_step(&s, "up"));
                                    }
                                    if Self::pill_button(ui, "Reset Cam", false).clicked() {
                                        self.mem.reset_cam_scan(&self.state);
                                    }
                                });
                            });

                            Self::section_card(ui, "02C • Camera Rotation RAM Hook (1:1 Yaw/Pitch)", |ui| {
                                ui.label(egui::RichText::new(cam_rot_txt).monospace().size(10.5));
                                ui.add_space(6.0);
                                ui.horizontal(|ui| {
                                    if Self::pill_button(ui, "Step A (Look Fwd)", false).clicked() {
                                        let m = Arc::clone(&self.mem);
                                        let s = Arc::clone(&self.state);
                                        std::thread::spawn(move || m.scan_cam_rot_step(&s, "init"));
                                    }
                                    if Self::pill_button(ui, "Step B (Turned)", false).clicked() {
                                        let m = Arc::clone(&self.mem);
                                        let s = Arc::clone(&self.state);
                                        std::thread::spawn(move || m.scan_cam_rot_step(&s, "turn"));
                                    }
                                    if Self::pill_button(ui, "Reset Rot", false).clicked() {
                                        self.mem.reset_cam_rot_scan(&self.state);
                                    }
                                });
                            });
                        });
                    }
                    NavTab::Phone => {
                        ui.label(egui::RichText::new("Phone Pairing & USB").color(egui::Color32::WHITE).strong().size(20.0));
                        ui.add_space(12.0);
                        Self::section_card(ui, "Mobile Bridge, QR & Auto-Discovery", |ui| {
                            ui.horizontal(|ui| {
                                if let Some(ref tex) = self.qr_tex {
                                    ui.image((tex.id(), egui::vec2(124.0, 124.0)));
                                }
                                ui.add_space(10.0);
                                ui.vertical(|ui| {
                                    ui.label(
                                        egui::RichText::new(format!("PC URL: http://{}:5000", self.local_ip))
                                            .monospace()
                                            .color(egui::Color32::WHITE)
                                            .size(12.0),
                                    );
                                    ui.add_space(4.0);
                                    ui.label(
                                        egui::RichText::new("AUTO-DISCOVERY BEACON: UDP :5010")
                                            .monospace()
                                            .color(egui::Color32::from_rgb(52, 199, 89))
                                            .size(10.5),
                                    );
                                    if !usb_txt.is_empty() {
                                        ui.add_space(4.0);
                                        ui.label(
                                            egui::RichText::new(usb_txt)
                                                .monospace()
                                                .color(egui::Color32::from_rgb(180, 180, 190))
                                                .size(10.5),
                                        );
                                    }
                                    ui.add_space(10.0);
                                    ui.horizontal(|ui| {
                                        if Self::pill_button(ui, "Refresh IP", false).clicked() {
                                            self.local_ip = detect_lan_ip();
                                        }
                                        if Self::pill_button(ui, "Copy URL", false).clicked() {
                                            ctx.copy_text(format!("http://{}:5000", self.local_ip));
                                        }
                                        if Self::pill_button(ui, "USB Tunnel (ADB)", snap.usb_tunnel_active).clicked() {
                                            let s = Arc::clone(&self.state);
                                            std::thread::spawn(move || {
                                                StreamController::start_usb_tunnel(&s);
                                            });
                                        }
                                    });
                                });
                            });
                        });
                    }
                    NavTab::Videos => {
                        let cur_dir = self.state.lock().unwrap().rec_dir.clone();
                        if self.last_video_dir != cur_dir || self.last_video_scan.elapsed() >= Duration::from_secs(2) {
                            self.refresh_video_list(&cur_dir);
                        }
                        if snap.recording && self.rec_started_at.is_none() {
                            self.rec_started_at = Some(Instant::now());
                        } else if !snap.recording {
                            self.rec_started_at = None;
                        }
                        if self.selected_video.is_none() && !self.video_list.is_empty() {
                            self.selected_video = Some(self.video_list[0].1.clone());
                        }
                        if let Some(sel) = self.selected_video.clone() {
                            let is_active_rec = snap.recording
                                && sel.file_name().and_then(|n| n.to_str()) == Some(snap.rec_file.as_str());
                            if sel.exists() && !is_active_rec {
                                self.ensure_video_thumbnail(ctx, &sel);
                            } else if !sel.exists() {
                                self.selected_video = None;
                                self.thumb_tex = None;
                            }
                        }

                        let avail_w = ui.available_width();
                        let ctrl_w = 228.0_f32;
                        let prev_w = (avail_w - ctrl_w - 14.0).max(260.0);

                        ui.horizontal_top(|ui| {
                            // LEFT CONTROLS COLUMN (AMD ReLive / Studio style)
                            ui.allocate_ui_with_layout(
                                egui::vec2(ctrl_w, ui.available_height()),
                                egui::Layout::top_down(egui::Align::LEFT),
                                |ui| {
                                    Self::section_card(ui, "Controls", |ui| {
                                        ui.horizontal(|ui| {
                                            for f in [30u32, 60] {
                                                if Self::pill_button(ui, &format!("{f} FPS"), snap.stream_fps == f).clicked() {
                                                    self.state.lock().unwrap().stream_fps = f;
                                                }
                                            }
                                        });
                                        ui.add_space(10.0);
                                        let rec_col = egui::Color32::from_rgb(229, 28, 58);
                                        let rec_btn = egui::Button::new(
                                            egui::RichText::new(if snap.recording { "Stop Recording" } else { "Start Recording" })
                                                .color(egui::Color32::WHITE)
                                                .strong()
                                                .size(12.5),
                                        )
                                        .fill(if snap.recording {
                                            egui::Color32::from_rgb(255, 69, 58)
                                        } else {
                                            rec_col
                                        })
                                        .min_size(egui::vec2(ui.available_width(), 38.0))
                                        .rounding(10.0);
                                        if ui.add(rec_btn).clicked() {
                                            self.stream.toggle_pc_recording(&self.state);
                                            if !snap.recording {
                                                self.last_video_scan = Instant::now() - Duration::from_secs(10);
                                            }
                                        }
                                        if let Some(started) = self.rec_started_at {
                                            let secs = started.elapsed().as_secs();
                                            ui.add_space(6.0);
                                            ui.label(
                                                egui::RichText::new(format!("REC {:02}:{:02}", secs / 60, secs % 60))
                                                    .color(egui::Color32::from_rgb(255, 69, 58))
                                                    .monospace()
                                                    .strong()
                                                    .size(12.0),
                                            );
                                        }
                                        ui.add_space(10.0);
                                        ui.separator();
                                        ui.add_space(8.0);
                                        let rec_aud = self.state.lock().unwrap().rec_audio;
                                        if Self::pill_button(
                                            ui,
                                            if rec_aud { "Game Audio: ON" } else { "Game Audio: OFF" },
                                            rec_aud,
                                        )
                                        .clicked()
                                        {
                                            let mut st = self.state.lock().unwrap();
                                            st.rec_audio = !st.rec_audio;
                                        }
                                        ui.add_space(10.0);
                                        ui.label(
                                            egui::RichText::new("Save Folder")
                                                .color(egui::Color32::from_rgb(142, 142, 147))
                                                .size(11.0),
                                        );
                                        let mut dir_buf = self.state.lock().unwrap().rec_dir.clone();
                                        let resp = ui.add(
                                            egui::TextEdit::singleline(&mut dir_buf)
                                                .desired_width(ui.available_width())
                                                .font(egui::TextStyle::Monospace),
                                        );
                                        if resp.changed() {
                                            let mut st = self.state.lock().unwrap();
                                            st.rec_dir = dir_buf;
                                            st.save_config();
                                        }
                                        ui.add_space(6.0);
                                        ui.horizontal(|ui| {
                                            if Self::pill_button(ui, "Open", false).clicked() {
                                                let dir = self.state.lock().unwrap().rec_dir.clone();
                                                let _ = std::fs::create_dir_all(&dir);
                                                let _ = std::process::Command::new("explorer").arg(&dir).spawn();
                                            }
                                            if Self::pill_button(ui, "Refresh", false).clicked() {
                                                self.refresh_video_list(&cur_dir);
                                            }
                                        });
                                    });
                                },
                            );

                            ui.add_space(14.0);

                            // RIGHT PREVIEW & SAVED CLIPS AREA
                            ui.allocate_ui_with_layout(
                                egui::vec2(prev_w, ui.available_height()),
                                egui::Layout::top_down(egui::Align::LEFT),
                                |ui| {
                                    Self::section_card(ui, "Preview", |ui| {
                                        let sel_opt = self.selected_video.clone();
                                        let mut to_delete: Option<PathBuf> = None;
                                        if let Some(ref sel_path) = sel_opt {
                                            let sel_name = sel_path
                                                .file_name()
                                                .and_then(|n| n.to_str())
                                                .unwrap_or("video.mp4");
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    egui::RichText::new(sel_name)
                                                        .color(egui::Color32::from_rgb(229, 229, 234))
                                                        .strong()
                                                        .size(12.0),
                                                );
                                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                    if Self::pill_button_tinted(
                                                        ui,
                                                        "Delete",
                                                        false,
                                                        egui::Color32::from_rgb(255, 69, 58),
                                                        egui::Color32::WHITE,
                                                    )
                                                    .clicked()
                                                    {
                                                        to_delete = Some(sel_path.clone());
                                                    }
                                                    if Self::pill_button(ui, "Show", false).clicked() {
                                                        let arg = format!("/select,{}", sel_path.to_string_lossy());
                                                        let _ = std::process::Command::new("explorer").arg(arg).spawn();
                                                    }
                                                    if Self::pill_button(ui, "Play", true).clicked() {
                                                        let _ = std::process::Command::new("cmd")
                                                            .args(["/C", "start", "", &sel_path.to_string_lossy()])
                                                            .spawn();
                                                    }
                                                });
                                            });
                                            ui.add_space(8.0);
                                        }

                                        let stage_h = (prev_w * 9.0 / 16.0).clamp(160.0, 260.0);
                                        egui::Frame::none()
                                            .fill(egui::Color32::from_rgb(9, 9, 11))
                                            .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(38, 38, 44)))
                                            .rounding(10.0)
                                            .show(ui, |ui| {
                                                ui.set_min_size(egui::vec2(ui.available_width(), stage_h));
                                                ui.centered_and_justified(|ui| {
                                                    if let Some(ref tex) = self.thumb_tex {
                                                        let max_w = ui.available_width().max(100.0);
                                                        ui.add(egui::Image::new((tex.id(), egui::vec2(max_w, stage_h))).rounding(8.0));
                                                    } else {
                                                        ui.label(
                                                            egui::RichText::new(if snap.recording {
                                                                "Recording in progress..."
                                                            } else {
                                                                "Select a clip below or click Start Recording"
                                                            })
                                                            .color(egui::Color32::from_rgb(135, 135, 145))
                                                            .size(12.5),
                                                        );
                                                    }
                                                });
                                            });

                                        if let Some(del_path) = to_delete {
                                            let _ = std::fs::remove_file(&del_path);
                                            self.selected_video = None;
                                            self.thumb_tex = None;
                                            self.refresh_video_list(&cur_dir);
                                        }
                                    });

                                    Self::section_card(ui, &format!("Saved Clips ({})", self.video_list.len()), |ui| {
                                        if self.video_list.is_empty() {
                                            ui.label(
                                                egui::RichText::new("No saved clips yet.")
                                                    .color(egui::Color32::from_rgb(140, 140, 150))
                                                    .size(11.5),
                                            );
                                        } else {
                                            for (idx, (name, path, size_bytes)) in self.video_list.iter().enumerate() {
                                                let size_str = if *size_bytes >= 1024 * 1024 {
                                                    format!("{:.1} MB", *size_bytes as f64 / (1024.0 * 1024.0))
                                                } else {
                                                    format!("{} KB", (*size_bytes / 1024).max(1))
                                                };
                                                let is_sel = self.selected_video.as_ref() == Some(path);
                                                let border = if is_sel {
                                                    egui::Color32::from_rgb(10, 132, 255)
                                                } else {
                                                    egui::Color32::from_rgb(40, 40, 48)
                                                };
                                                ui.push_id(("clip_row", idx), |ui| {
                                                    let row_resp = egui::Frame::none()
                                                        .fill(egui::Color32::from_rgb(30, 30, 34))
                                                        .stroke(egui::Stroke::new(1.0_f32, border))
                                                        .rounding(8.0)
                                                        .inner_margin(egui::Margin::symmetric(10.0, 7.0))
                                                        .show(ui, |ui| {
                                                            ui.horizontal(|ui| {
                                                                ui.label(
                                                                    egui::RichText::new(name)
                                                                        .color(egui::Color32::WHITE)
                                                                        .strong()
                                                                        .size(11.5),
                                                                );
                                                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                                    ui.label(
                                                                        egui::RichText::new(&size_str)
                                                                            .color(egui::Color32::from_rgb(142, 142, 147))
                                                                            .monospace()
                                                                            .size(10.5),
                                                                    );
                                                                });
                                                            });
                                                        })
                                                        .response
                                                        .interact(egui::Sense::click());
                                                    if row_resp.clicked() {
                                                        self.selected_video = Some(path.clone());
                                                    }
                                                });
                                                ui.add_space(4.0);
                                            }
                                        }
                                    });
                                },
                            );
                        });
                    }
                    NavTab::Settings => {
                        ui.label(egui::RichText::new("Settings").color(egui::Color32::WHITE).strong().size(22.0));
                        ui.add_space(14.0);

                        egui::CollapsingHeader::new(egui::RichText::new("Camera & Feel").color(egui::Color32::WHITE).strong().size(13.0))
                            .default_open(true)
                            .show(ui, |ui| {
                                ui.add_space(6.0);
                                ui.horizontal(|ui| {
                                    for sp in ["CINEMATIC", "DRIFT", "HANDHELD"] {
                                        if Self::pill_button(ui, sp, snap.shoot_preset == sp).clicked() {
                                            let mut st = self.state.lock().unwrap();
                                            st.shoot_preset = sp.to_string();
                                            match sp {
                                                "CINEMATIC" => { st.gyro_sensitivity = 4.2; st.gyro_smoothing = 0.48; st.steady_mode = true; st.roll_mode = false; }
                                                "DRIFT" => { st.gyro_sensitivity = 8.4; st.gyro_smoothing = 0.08; st.steady_mode = false; st.track_mode = true; }
                                                _ => { st.gyro_sensitivity = 6.0; st.gyro_smoothing = 0.05; st.steady_mode = false; st.roll_mode = true; }
                                            }
                                        }
                                    }
                                });
                                ui.add_space(6.0);
                                let mut st = self.state.lock().unwrap();
                                ui.add(egui::Slider::new(&mut st.gyro_sensitivity, 0.5..=25.0).text("Gyro Sensitivity"));
                                ui.add(egui::Slider::new(&mut st.gyro_smoothing, 0.0..=0.85).text("Gyro Smoothing"));
                                ui.add(egui::Slider::new(&mut st.track_strength, 0.5..=6.0).text("Track Orbit Speed"));
                            });
                        ui.separator();

                        egui::CollapsingHeader::new(egui::RichText::new("Tracking & Walking").color(egui::Color32::WHITE).strong().size(13.0))
                            .default_open(false)
                            .show(ui, |ui| {
                                ui.add_space(6.0);
                                ui.horizontal_wrapped(|ui| {
                                    if Self::pill_button(ui, &format!("WALK SRC: {}", snap.walk_source), snap.walk_source != "OFF").clicked() {
                                        let mut st = self.state.lock().unwrap();
                                        st.walk_source = match st.walk_source.as_str() {
                                            "HYBRID" => "AR",
                                            "AR" => "STEP",
                                            "STEP" => "OFF",
                                            _ => "HYBRID",
                                        }.to_string();
                                    }
                                    let mg = self.state.lock().unwrap().mouse_gyro;
                                    if Self::pill_button(ui, "1:1 MOUSE GYRO", mg).clicked() {
                                        let mut st = self.state.lock().unwrap();
                                        st.mouse_gyro = !st.mouse_gyro;
                                    }
                                    if Self::pill_button(ui, "TRACK", snap.track_mode).clicked() {
                                        let mut st = self.state.lock().unwrap();
                                        st.track_mode = !st.track_mode;
                                    }
                                    if Self::pill_button(ui, "STEADY", snap.steady_mode).clicked() {
                                        let mut st = self.state.lock().unwrap();
                                        st.steady_mode = !st.steady_mode;
                                        st.gyro_smoothing = if st.steady_mode { 0.48 } else { 0.10 };
                                    }
                                    if Self::pill_button(ui, "ROLL", snap.roll_mode).clicked() {
                                        let mut st = self.state.lock().unwrap();
                                        st.roll_mode = !st.roll_mode;
                                    }
                                });
                            });
                        ui.separator();

                        egui::CollapsingHeader::new(egui::RichText::new("Live View & Stream").color(egui::Color32::WHITE).strong().size(13.0))
                            .default_open(false)
                            .show(ui, |ui| {
                                ui.add_space(6.0);
                                ui.horizontal(|ui| {
                                    for r in ["720P", "1080P", "2K"] {
                                        if Self::pill_button(ui, r, snap.stream_res == r).clicked() {
                                            self.state.lock().unwrap().stream_res = r.to_string();
                                            self.stream.trigger_restart(&self.state);
                                        }
                                    }
                                    ui.add_space(10.0);
                                    for f in [30u32, 60, 120] {
                                        if Self::pill_button(ui, &format!("{f} FPS"), snap.stream_fps == f).clicked() {
                                            self.state.lock().unwrap().stream_fps = f;
                                            self.stream.trigger_restart(&self.state);
                                        }
                                    }
                                });
                            });
                        ui.separator();

                        egui::CollapsingHeader::new(egui::RichText::new("Recording").color(egui::Color32::WHITE).strong().size(13.0))
                            .default_open(false)
                            .show(ui, |ui| {
                                ui.add_space(6.0);
                                ui.horizontal(|ui| {
                                    let mut dir_buf = self.state.lock().unwrap().rec_dir.clone();
                                    let resp = ui.add(egui::TextEdit::singleline(&mut dir_buf).desired_width(280.0).font(egui::TextStyle::Monospace));
                                    if resp.changed() {
                                        let mut st = self.state.lock().unwrap();
                                        st.rec_dir = dir_buf;
                                        st.save_config();
                                    }
                                    if Self::pill_button(ui, "Open Folder", false).clicked() {
                                        let dir = self.state.lock().unwrap().rec_dir.clone();
                                        let _ = std::fs::create_dir_all(&dir);
                                        let _ = std::process::Command::new("explorer").arg(&dir).spawn();
                                    }
                                });
                            });
                        ui.separator();

                        egui::CollapsingHeader::new(egui::RichText::new("Game outputs and ports").color(egui::Color32::WHITE).strong().size(13.0))
                            .default_open(false)
                            .show(ui, |ui| {
                                ui.add_space(6.0);
                                if Self::pill_button(ui, "OPENTRACK UDP (:4242)", snap.opentrack_enabled).clicked() {
                                    let mut st = self.state.lock().unwrap();
                                    st.opentrack_enabled = !st.opentrack_enabled;
                                    st.ot_pose = [0.0; 6];
                                    st.save_config();
                                }
                                ui.add_space(6.0);
                                ui.label(
                                    egui::RichText::new("HTTP :5000 • Sensors UDP :5005 / TCP :5007 • Video UDP :5009 / TCP :5006 • Audio :5008 • Discovery :5010")
                                        .monospace()
                                        .color(egui::Color32::from_rgb(135, 135, 145))
                                        .size(10.0),
                                );
                            });
                    }
                });
            });
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.state.lock().unwrap().running = false;
        self.stream.stop_all(&self.state);
    }
}

impl DenzApp {
    fn pill_btn_widget(label: &str, active: bool) -> egui::Button<'_> {
        let fill = if active {
            egui::Color32::from_rgb(10, 132, 255)
        } else {
            egui::Color32::from_rgb(36, 36, 40)
        };
        let text_col = if active {
            egui::Color32::WHITE
        } else {
            egui::Color32::from_rgb(229, 229, 234)
        };
        let stroke = if active {
            egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(10, 132, 255))
        } else {
            egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(56, 56, 62))
        };
        egui::Button::new(egui::RichText::new(label).color(text_col).strong().size(11.0))
            .fill(fill)
            .stroke(stroke)
            .rounding(10.0)
    }
}

fn main() -> eframe::Result<()> {
    let input = InputController::new();
    let state = Arc::new(Mutex::new(AppState::new(input.xbox_ready)));
    let mem = MemoryBridge::new();
    let stream = StreamController::new();

    {
        let s = Arc::clone(&state);
        let ip = detect_lan_ip();
        std::thread::spawn(move || run_discovery_beacon(s, ip, 5010));
    }
    {
        let s = Arc::clone(&state);
        let i = Arc::clone(&input);
        let m = Arc::clone(&mem);
        std::thread::spawn(move || physics_and_memory_loop(s, i, m));
    }
    {
        let s = Arc::clone(&state);
        let i = Arc::clone(&input);
        let m = Arc::clone(&mem);
        std::thread::spawn(move || run_udp_sensor_loop(s, i, m, 5005));
    }
    {
        let s = Arc::clone(&state);
        let i = Arc::clone(&input);
        let m = Arc::clone(&mem);
        std::thread::spawn(move || run_tcp_sensor_server(s, i, m, 5007));
    }
    {
        let st_srv = Arc::clone(&stream);
        let s = Arc::clone(&state);
        std::thread::spawn(move || st_srv.run_h264_server(s, 5006));
    }
    {
        let st_srv = Arc::clone(&stream);
        let s = Arc::clone(&state);
        std::thread::spawn(move || st_srv.run_udp_h264_server(s, 5009));
    }
    {
        let s = Arc::clone(&state);
        std::thread::spawn(move || run_audio_server(s, 5008));
    }
    {
        let s = Arc::clone(&state);
        let i = Arc::clone(&input);
        let m = Arc::clone(&mem);
        let st_srv = Arc::clone(&stream);
        std::thread::spawn(move || run_http_server(s, i, m, st_srv, 5000));
    }

    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([1060.0, 700.0])
        .with_title(format!("DENZ // Studio v{APP_VERSION_NAME}"));
    if let Ok(img) = image::load_from_memory(LOGO_PNG) {
        let rgba = img.to_rgba8();
        let (w, h) = (rgba.width(), rgba.height());
        viewport = viewport.with_icon(Arc::new(egui::IconData {
            rgba: rgba.into_raw(),
            width: w,
            height: h,
        }));
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "DENZ Studio",
        options,
        Box::new(move |_cc| Ok(Box::new(DenzApp::new(state, input, mem, stream)))),
    )
}

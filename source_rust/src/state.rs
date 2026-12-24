use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub const APP_VERSION_CODE: u32 = 63;
pub const APP_VERSION_NAME: &str = "10.25";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersistConfig {
    pub hud_memory_addr: usize,
    pub cam_y_addr: usize,
    #[serde(default)]
    pub cam_yaw_addr: usize,
    #[serde(default)]
    pub rec_dir: String,
    #[serde(default)]
    pub game_profile: String,
    #[serde(default)]
    pub opentrack_enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct StateSnapshot {
    pub ok: bool,
    pub hud_visible: bool,
    pub hud_locked: bool,
    pub walk_mode: bool,
    pub walk_source: String,
    pub mouse_gyro: bool,
    pub track_mode: bool,
    pub steady_mode: bool,
    pub roll_mode: bool,
    pub usb_tunnel_active: bool,
    pub stream_enabled: bool,
    pub stream_orient: String,
    pub stream_res: String,
    pub stream_fps: u32,
    pub recording: bool,
    pub rec_audio: bool,
    pub rec_file: String,
    pub rec_dir: String,
    pub cam_mode: String,
    pub cam_preset: String,
    pub shoot_preset: String,
    pub fh6_connected: bool,
    pub game_profile: String,
    pub opentrack_enabled: bool,
    pub gyro_sensitivity: f32,
    pub gyro_smoothing: f32,
}

pub struct AppState {
    pub running: bool,
    pub fh6_connected: bool,
    pub pid: Option<u32>,
    pub fh6_hud_visible: bool,
    pub walk_mode: bool,
    pub walk_source: String,
    pub mouse_gyro: bool,
    pub track_mode: bool,
    pub steady_mode: bool,
    pub roll_mode: bool,
    pub usb_tunnel_active: bool,
    pub phone_gyro_active: bool,
    pub rmb_held: bool,
    pub stream_enabled: bool,
    pub stream_orient: String,
    pub stream_res: String,
    pub stream_fps: u32,
    pub stream_restart: bool,
    pub recording: bool,
    pub rec_audio: bool,
    pub rec_file: String,
    pub rec_dir: String,
    pub phone_keys: HashMap<String, bool>,
    pub cam_mode: String,
    pub cam_preset: String,
    pub shoot_preset: String,
    pub game_profile: String,
    pub opentrack_enabled: bool,
    pub ot_pose: [f64; 6], // [x, y, z, yaw, pitch, roll]

    pub hud_memory_addr: usize,
    pub cam_y_addr: usize,
    pub cam_yaw_addr: usize,
    pub hud_status_text: String,
    pub cam_ram_status_text: String,
    pub cam_rot_status_text: String,
    pub usb_status_text: String,

    pub gyro_smoothing: f32,
    pub gyro_sensitivity: f32,
    pub track_strength: f32,
    pub track_strafe_x: f32,

    pub smooth_yaw: f32,
    pub smooth_pitch: f32,
    pub last_sensor_time: f64,
    pub last_walk_seq: i64,
}

impl AppState {
    pub fn new(xbox_ready: bool) -> Self {
        let mut phone_keys = HashMap::new();
        for k in ["w", "a", "s", "d", "shift", "c"] {
            phone_keys.insert(k.to_string(), false);
        }
        let mut s = Self {
            running: true,
            fh6_connected: false,
            pid: None,
            fh6_hud_visible: true,
            walk_mode: true,
            walk_source: "HYBRID".to_string(),
            mouse_gyro: true,
            track_mode: false,
            steady_mode: false,
            roll_mode: false,
            usb_tunnel_active: false,
            phone_gyro_active: false,
            rmb_held: false,
            stream_enabled: true,
            stream_orient: "portrait".to_string(),
            stream_res: "1080P".to_string(),
            stream_fps: 60,
            stream_restart: false,
            recording: false,
            rec_audio: true,
            rec_file: String::new(),
            rec_dir: Self::default_rec_dir(),
            phone_keys,
            cam_mode: if xbox_ready {
                "XBOX_CONTROLLER".to_string()
            } else {
                "PHOTO_DRONE".to_string()
            },
            cam_preset: "FREE".to_string(),
            shoot_preset: "HANDHELD".to_string(),
            game_profile: "FH6".to_string(),
            opentrack_enabled: false,
            ot_pose: [0.0; 6],
            hud_memory_addr: 0,
            cam_y_addr: 0,
            cam_yaw_addr: 0,
            hud_status_text: "Click Auto-Scan HUD while driving (or Step A -> Pause -> Step B).".to_string(),
            cam_ram_status_text: "Enter Drone/Photo Mode and click Auto-Scan Cam for 6DoF RAM.".to_string(),
            cam_rot_status_text: "Look straight -> Step A, turn camera -> Step B for 1:1 RAM look.".to_string(),
            usb_status_text: String::new(),
            gyro_smoothing: 0.10,
            gyro_sensitivity: 6.0,
            track_strength: 2.2,
            track_strafe_x: 0.0,
            smooth_yaw: 0.0,
            smooth_pitch: 0.0,
            last_sensor_time: 0.0,
            last_walk_seq: -1,
        };
        s.load_config();
        s
    }

    pub fn default_rec_dir() -> String {
        if let Ok(profile) = std::env::var("USERPROFILE") {
            let p = PathBuf::from(profile).join("Videos").join("denz");
            return p.to_string_lossy().to_string();
        }
        "recordings".to_string()
    }

    pub fn config_path() -> PathBuf {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()))
            .unwrap_or_else(|| PathBuf::from("."));
        exe_dir.join("fh6_config.json")
    }

    pub fn load_config(&mut self) {
        if let Ok(raw) = std::fs::read_to_string(Self::config_path()) {
            if let Ok(cfg) = serde_json::from_str::<PersistConfig>(&raw) {
                self.hud_memory_addr = cfg.hud_memory_addr;
                self.cam_y_addr = cfg.cam_y_addr;
                self.cam_yaw_addr = cfg.cam_yaw_addr;
                if !cfg.rec_dir.trim().is_empty() {
                    self.rec_dir = cfg.rec_dir;
                }
                if matches!(cfg.game_profile.as_str(), "FH6" | "ASSETTO_CORSA" | "BUS_SIM" | "GENERIC") {
                    self.game_profile = cfg.game_profile;
                    self.opentrack_enabled = cfg.opentrack_enabled;
                }
                if self.hud_memory_addr != 0 {
                    self.hud_status_text = format!("LOCKED @ 0x{:X}", self.hud_memory_addr);
                }
                if self.cam_y_addr != 0 {
                    self.cam_ram_status_text = format!("CAM Y LOCKED @ 0x{:X}", self.cam_y_addr);
                }
                if self.cam_yaw_addr != 0 {
                    self.cam_rot_status_text = format!("CAM ROT LOCKED @ 0x{:X}", self.cam_yaw_addr);
                }
            }
        }
    }

    pub fn save_config(&self) {
        let cfg = PersistConfig {
            hud_memory_addr: self.hud_memory_addr,
            cam_y_addr: self.cam_y_addr,
            cam_yaw_addr: self.cam_yaw_addr,
            rec_dir: self.rec_dir.clone(),
            game_profile: self.game_profile.clone(),
            opentrack_enabled: self.opentrack_enabled,
        };
        if let Ok(json) = serde_json::to_string_pretty(&cfg) {
            let _ = std::fs::write(Self::config_path(), json);
        }
    }

    pub fn snapshot(&self) -> StateSnapshot {
        StateSnapshot {
            ok: true,
            hud_visible: self.fh6_hud_visible,
            hud_locked: self.hud_memory_addr != 0,
            walk_mode: self.walk_mode,
            walk_source: self.walk_source.clone(),
            mouse_gyro: self.mouse_gyro,
            track_mode: self.track_mode,
            steady_mode: self.steady_mode,
            roll_mode: self.roll_mode,
            usb_tunnel_active: self.usb_tunnel_active,
            stream_enabled: self.stream_enabled,
            stream_orient: self.stream_orient.clone(),
            stream_res: self.stream_res.clone(),
            stream_fps: self.stream_fps,
            recording: self.recording,
            rec_audio: self.rec_audio,
            rec_file: self.rec_file.clone(),
            rec_dir: self.rec_dir.clone(),
            cam_mode: self.cam_mode.clone(),
            cam_preset: self.cam_preset.clone(),
            shoot_preset: self.shoot_preset.clone(),
            fh6_connected: self.fh6_connected,
            game_profile: self.game_profile.clone(),
            opentrack_enabled: self.opentrack_enabled,
            gyro_sensitivity: self.gyro_sensitivity,
            gyro_smoothing: self.gyro_smoothing,
        }
    }
}

pub type SharedState = Arc<Mutex<AppState>>;

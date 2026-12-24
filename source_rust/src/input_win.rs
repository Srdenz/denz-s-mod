use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use vigem_client::{Client, TargetId, XButtons, XGamepad, Xbox360Wired};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, MAPVK_VK_TO_VSC, MOUSEINPUT,
    MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_WHEEL,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

use crate::state::SharedState;

pub struct InputController {
    xbox_pad: Mutex<Option<Xbox360Wired<Client>>>,
    gamepad_state: Mutex<XGamepad>,
    pub xbox_ready: bool,
    xbox_rx: Mutex<f32>,
    xbox_ry: Mutex<f32>,
    xbox_last_input: Mutex<Instant>,
    gyro_rx: Mutex<f32>,
    gyro_ry: Mutex<f32>,
    gyro_last_time: Mutex<Instant>,
    arrow_until: Mutex<[Option<Instant>; 4]>, // up, down, left, right
    arrow_held: Mutex<[bool; 4]>,
    mouse_acc_x: Mutex<f32>,
    mouse_acc_y: Mutex<f32>,
}

const ARROW_VK: [u16; 4] = [0x26, 0x28, 0x25, 0x27]; // UP, DOWN, LEFT, RIGHT

impl InputController {
    pub fn new() -> Arc<Self> {
        let (pad_opt, ready) = match Client::connect() {
            Ok(client) => {
                let mut target = Xbox360Wired::new(client, TargetId::XBOX360_WIRED);
                if target.plugin().is_ok() {
                    let _ = target.wait_ready();
                    (Some(target), true)
                } else {
                    (None, false)
                }
            }
            Err(_) => (None, false),
        };
        let now = Instant::now();
        Arc::new(Self {
            xbox_pad: Mutex::new(pad_opt),
            gamepad_state: Mutex::new(XGamepad::default()),
            xbox_ready: ready,
            xbox_rx: Mutex::new(0.0),
            xbox_ry: Mutex::new(0.0),
            xbox_last_input: Mutex::new(now),
            gyro_rx: Mutex::new(0.0),
            gyro_ry: Mutex::new(0.0),
            gyro_last_time: Mutex::new(now),
            arrow_until: Mutex::new([None; 4]),
            arrow_held: Mutex::new([false; 4]),
            mouse_acc_x: Mutex::new(0.0),
            mouse_acc_y: Mutex::new(0.0),
        })
    }

    pub fn set_hardware_key(vk: u16, down: bool) {
        unsafe {
            let scan = MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) as u16;
            let mut flags = KEYEVENTF_SCANCODE;
            if matches!(vk, 0x25 | 0x26 | 0x27 | 0x28) {
                flags |= KEYEVENTF_EXTENDEDKEY;
            }
            if !down {
                flags |= KEYEVENTF_KEYUP;
            }
            let input = INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: Default::default(),
                        wScan: scan,
                        dwFlags: flags,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            };
            SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
        }
    }

    pub fn tap_hardware_key(vk: u16, hold_ms: u64) {
        Self::set_hardware_key(vk, true);
        std::thread::sleep(Duration::from_millis(hold_ms));
        Self::set_hardware_key(vk, false);
    }

    pub fn vk_for_name(name: &str) -> Option<u16> {
        match name {
            "w" => Some(0x57),
            "a" => Some(0x41),
            "s" => Some(0x53),
            "d" => Some(0x44),
            "q" => Some(0x51),
            "e" => Some(0x45),
            "shift" => Some(0x10),
            "c" => Some(0x43),
            "up" => Some(0x26),
            "down" => Some(0x28),
            "left" => Some(0x25),
            "right" => Some(0x27),
            _ => None,
        }
    }

    pub fn send_hardware_mouse_acc(&self, dx: f32, dy: f32) {
        let mut ax = self.mouse_acc_x.lock().unwrap();
        let mut ay = self.mouse_acc_y.lock().unwrap();
        *ax += dx;
        *ay += dy;
        let idx = ax.trunc() as i32;
        let idy = ay.trunc() as i32;
        *ax -= idx as f32;
        *ay -= idy as f32;
        if idx != 0 || idy != 0 {
            Self::send_hardware_mouse(idx as f32, idy as f32);
        }
    }

    pub fn send_hardware_mouse(dx: f32, dy: f32) {
        let idx = dx.round() as i32;
        let idy = dy.round() as i32;
        if idx == 0 && idy == 0 {
            return;
        }
        unsafe {
            let input = INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dx: idx,
                        dy: idy,
                        mouseData: 0,
                        dwFlags: MOUSEEVENTF_MOVE,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            };
            SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
        }
    }

    pub fn set_right_mouse_hold(hold: bool) {
        unsafe {
            let input = INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dx: 0,
                        dy: 0,
                        mouseData: 0,
                        dwFlags: if hold {
                            MOUSEEVENTF_RIGHTDOWN
                        } else {
                            MOUSEEVENTF_RIGHTUP
                        },
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            };
            SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
        }
    }

    pub fn send_mouse_wheel(delta: i32) {
        unsafe {
            let input = INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dx: 0,
                        dy: 0,
                        mouseData: delta as u32,
                        dwFlags: MOUSEEVENTF_WHEEL,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            };
            SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
        }
    }

    pub fn release_all_arrow_keys(&self) {
        let mut until = self.arrow_until.lock().unwrap();
        let mut held = self.arrow_held.lock().unwrap();
        for i in 0..4 {
            until[i] = None;
            if held[i] {
                held[i] = false;
                Self::set_hardware_key(ARROW_VK[i], false);
            }
        }
    }

    pub fn update_arrow_camera_holds(&self) {
        let now = Instant::now();
        let until = self.arrow_until.lock().unwrap();
        let mut held = self.arrow_held.lock().unwrap();
        for i in 0..4 {
            let should = until[i].map(|t| now < t).unwrap_or(false);
            if should != held[i] {
                held[i] = should;
                Self::set_hardware_key(ARROW_VK[i], should);
            }
        }
    }

    pub fn update_xbox_right_stick(&self) {
        if !self.xbox_ready {
            return;
        }
        let now = Instant::now();
        let mut decayed = false;
        let mut grx = self.gyro_rx.lock().unwrap();
        let mut gry = self.gyro_ry.lock().unwrap();
        let g_last = *self.gyro_last_time.lock().unwrap();
        if now.duration_since(g_last).as_secs_f32() > 0.028 && (*grx != 0.0 || *gry != 0.0) {
            *grx = if grx.abs() < 0.035 { 0.0 } else { *grx * 0.72 };
            *gry = if gry.abs() < 0.035 { 0.0 } else { *gry * 0.72 };
            decayed = true;
        }
        let last_in = *self.xbox_last_input.lock().unwrap();
        let mut xrx = self.xbox_rx.lock().unwrap();
        let mut xry = self.xbox_ry.lock().unwrap();
        if decayed || (now.duration_since(last_in).as_secs_f32() > 0.028 && (*xrx != 0.0 || *xry != 0.0)) {
            let rx = (*grx).clamp(-1.0, 1.0);
            let ry = (*gry).clamp(-1.0, 1.0);
            if (rx - *xrx).abs() > 0.001 || (ry - *xry).abs() > 0.001 {
                *xrx = rx;
                *xry = ry;
                if let Some(ref mut pad) = *self.xbox_pad.lock().unwrap() {
                    let mut gp = self.gamepad_state.lock().unwrap();
                    gp.thumb_rx = (rx * 32767.0) as i16;
                    gp.thumb_ry = (ry * 32767.0) as i16;
                    let _ = pad.update(&*gp);
                }
            }
        }
    }

    pub fn send_camera_delta(&self, state: &SharedState, dx: f32, dy: f32, _is_bob: bool) {
        let (mode, mouse_gyro) = {
            let st = state.lock().unwrap();
            (st.cam_mode.clone(), st.mouse_gyro)
        };
        if mouse_gyro && mode != "PHOTO_DRONE" {
            self.send_hardware_mouse_acc(dx * 2.4, dy * 2.4);
            return;
        }
        if mode == "XBOX_CONTROLLER" && self.xbox_ready {
            let now = Instant::now();
            let ux = (dx / 8.5).clamp(-1.0, 1.0);
            let uy = (-dy / 8.5).clamp(-1.0, 1.0);
            if ux.abs() < 0.004 && uy.abs() < 0.004 {
                return;
            }
            let tgx = if ux.abs() >= 0.004 {
                (0.04 + 0.96 * ux.abs().powf(0.85)).copysign(ux)
            } else {
                0.0
            };
            let tgy = if uy.abs() >= 0.004 {
                (0.04 + 0.96 * uy.abs().powf(0.85)).copysign(uy)
            } else {
                0.0
            };
            let mut grx = self.gyro_rx.lock().unwrap();
            let mut gry = self.gyro_ry.lock().unwrap();
            *grx += (tgx - *grx) * 0.58;
            *gry += (tgy - *gry) * 0.58;
            *self.gyro_last_time.lock().unwrap() = now;

            let rx = (*grx).clamp(-1.0, 1.0);
            let ry = (*gry).clamp(-1.0, 1.0);
            *self.xbox_rx.lock().unwrap() = rx;
            *self.xbox_ry.lock().unwrap() = ry;
            *self.xbox_last_input.lock().unwrap() = now;
            if let Some(ref mut pad) = *self.xbox_pad.lock().unwrap() {
                let mut gp = self.gamepad_state.lock().unwrap();
                gp.thumb_rx = (rx * 32767.0) as i16;
                gp.thumb_ry = (ry * 32767.0) as i16;
                let _ = pad.update(&*gp);
            }
        } else if mode == "PHOTO_DRONE" {
            let now = Instant::now();
            let dz = 0.35f32;
            {
                let mut until = self.arrow_until.lock().unwrap();
                if dx > dz {
                    let dur = Duration::from_secs_f32((dx * 0.012).min(0.12));
                    until[3] = Some(now + dur);
                    until[2] = None;
                } else if dx < -dz {
                    let dur = Duration::from_secs_f32((-dx * 0.012).min(0.12));
                    until[2] = Some(now + dur);
                    until[3] = None;
                }
                if dy > dz {
                    let dur = Duration::from_secs_f32((dy * 0.012).min(0.12));
                    until[1] = Some(now + dur);
                    until[0] = None;
                } else if dy < -dz {
                    let dur = Duration::from_secs_f32((-dy * 0.012).min(0.12));
                    until[0] = Some(now + dur);
                    until[1] = None;
                }
            }
            self.update_arrow_camera_holds();
        } else {
            Self::send_hardware_mouse(dx, dy);
        }
    }

    pub fn apply_walk_stick(&self, state: &SharedState, x: f32, y: f32, z: f32) {
        let x = x.clamp(-1.0, 1.0);
        let y = y.clamp(-1.0, 1.0);
        let z = z.clamp(-1.0, 1.0);
        let dz = 0.10f32;
        let desired = [("a", x < -dz), ("d", x > dz), ("w", y < -dz), ("s", y > dz)];
        let cam_mode = {
            let mut st = state.lock().unwrap();
            st.track_strafe_x = if x.abs() > 0.08 { x } else { 0.0 };
            st.cam_mode.clone()
        };

        if cam_mode == "XBOX_CONTROLLER" && self.xbox_ready {
            {
                let mut st = state.lock().unwrap();
                for (k, down) in desired {
                    st.phone_keys.insert(k.to_string(), down);
                }
            }
            if let Some(ref mut pad) = *self.xbox_pad.lock().unwrap() {
                let mut gp = self.gamepad_state.lock().unwrap();
                gp.thumb_lx = (x * 32767.0) as i16;
                gp.thumb_ly = (-y * 32767.0) as i16;
                gp.right_trigger = if z > 0.22 { (z * 255.0) as u8 } else { 0 };
                gp.left_trigger = if z < -0.22 { (-z * 255.0) as u8 } else { 0 };
                let _ = pad.update(&*gp);
            }
        } else {
            let mut st = state.lock().unwrap();
            for (k, down) in desired {
                let prev = *st.phone_keys.get(k).unwrap_or(&false);
                if prev != down {
                    st.phone_keys.insert(k.to_string(), down);
                    if let Some(vk) = Self::vk_for_name(k) {
                        Self::set_hardware_key(vk, down);
                    }
                }
            }
        }
    }

    pub fn tap_dpad_zoom(&self, zoom_up: bool) {
        if let Some(ref mut pad) = *self.xbox_pad.lock().unwrap() {
            let btn = if zoom_up { XButtons::UP } else { XButtons::DOWN };
            {
                let mut gp = self.gamepad_state.lock().unwrap();
                gp.buttons = XButtons { raw: btn };
                let _ = pad.update(&*gp);
            }
            std::thread::sleep(Duration::from_millis(60));
            {
                let mut gp = self.gamepad_state.lock().unwrap();
                gp.buttons = XButtons::default();
                let _ = pad.update(&*gp);
            }
        }
    }

    pub fn pulse_trigger(&self, up: bool) {
        if let Some(ref mut pad) = *self.xbox_pad.lock().unwrap() {
            {
                let mut gp = self.gamepad_state.lock().unwrap();
                if up {
                    gp.right_trigger = 190;
                } else {
                    gp.left_trigger = 190;
                }
                let _ = pad.update(&*gp);
            }
            std::thread::sleep(Duration::from_millis(80));
            {
                let mut gp = self.gamepad_state.lock().unwrap();
                gp.right_trigger = 0;
                gp.left_trigger = 0;
                let _ = pad.update(&*gp);
            }
        }
    }

    pub fn recenter_sticks(&self) {
        *self.xbox_rx.lock().unwrap() = 0.0;
        *self.xbox_ry.lock().unwrap() = 0.0;
        *self.gyro_rx.lock().unwrap() = 0.0;
        *self.gyro_ry.lock().unwrap() = 0.0;
        if let Some(ref mut pad) = *self.xbox_pad.lock().unwrap() {
            let mut gp = self.gamepad_state.lock().unwrap();
            *gp = XGamepad::default();
            let _ = pad.update(&*gp);
        }
        self.release_all_arrow_keys();
    }

    pub fn apply_camera_preset(&self, state: &SharedState, preset: &str) {
        let p = preset.to_uppercase();
        if !matches!(p.as_str(), "CAR" | "FREE" | "CHASE" | "DRONE" | "HEAD" | "PASSENGER") {
            return;
        }
        let mode = match p.as_str() {
            "CAR" | "FREE" | "CHASE" => {
                if self.xbox_ready { "XBOX_CONTROLLER" } else { "PHOTO_DRONE" }
            }
            "DRONE" => "PHOTO_DRONE",
            _ => "DRIVING_FREELOOK",
        };
        let (was_rmb, connected) = {
            let mut st = state.lock().unwrap();
            st.cam_preset = p.clone();
            st.cam_mode = mode.to_string();
            let rmb = st.rmb_held;
            if rmb && mode != "DRIVING_FREELOOK" {
                st.rmb_held = false;
            }
            (rmb, st.fh6_connected)
        };
        self.release_all_arrow_keys();
        if was_rmb && mode != "DRIVING_FREELOOK" {
            Self::set_right_mouse_hold(false);
        }
        if p == "PASSENGER" && connected {
            std::thread::spawn(|| {
                Self::set_hardware_key(0x44, true);
                std::thread::sleep(Duration::from_millis(220));
                Self::set_hardware_key(0x44, false);
            });
        }
    }

    pub fn is_fh6_foreground(state: &SharedState) -> bool {
        let (connected, pid_opt) = {
            let st = state.lock().unwrap();
            (st.fh6_connected, st.pid)
        };
        if !connected || pid_opt.is_none() {
            return true;
        }
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.0.is_null() {
                return false;
            }
            let mut fg_pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut fg_pid));
            Some(fg_pid) == pid_opt
        }
    }
}

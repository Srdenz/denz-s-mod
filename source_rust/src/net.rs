use serde_json::Value;
use std::io::Read;
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tiny_http::{Header, Method, Response, Server};

use crate::input_win::InputController;
use crate::memory_win::MemoryBridge;
use crate::state::{SharedState, APP_VERSION_CODE, APP_VERSION_NAME};
use crate::stream::StreamController;

fn send_opentrack_packet(pose: [f64; 6]) {
    static OT_SOCK: OnceLock<UdpSocket> = OnceLock::new();
    let sock = OT_SOCK.get_or_init(|| UdpSocket::bind("0.0.0.0:0").expect("ot udp"));
    let mut buf = [0u8; 48];
    for (i, val) in pose.iter().enumerate() {
        buf[i * 8..(i + 1) * 8].copy_from_slice(&val.to_le_bytes());
    }
    let _ = sock.send_to(&buf, "127.0.0.1:4242");
}

fn now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

pub fn process_sensor_input(
    state: &SharedState,
    input: &InputController,
    mem: &MemoryBridge,
    yaw: f32,
    pitch: f32,
    source: &str,
    active: bool,
) {
    let (sens, smoothing, cam_mode, connected, rmb_held) = {
        let st = state.lock().unwrap();
        (
            st.gyro_sensitivity,
            st.gyro_smoothing,
            st.cam_mode.clone(),
            st.fh6_connected,
            st.rmb_held,
        )
    };
    let scale = sens * if source == "gyro" { 1.10 } else { 0.65 };
    let raw_dx = yaw * scale;
    let raw_dy = pitch * scale;

    if source == "gyro" && raw_dx.abs() < 0.005 && raw_dy.abs() < 0.005 {
        let mut st = state.lock().unwrap();
        st.smooth_yaw *= 0.5;
        st.smooth_pitch *= 0.5;
        return;
    }

    {
        let mut st = state.lock().unwrap();
        st.last_sensor_time = now_secs();
        st.phone_gyro_active = active;
    }

    if !InputController::is_fh6_foreground(state) {
        return;
    }

    let (out_dx, out_dy) = if source == "gyro" {
        let alpha = (1.0 - smoothing).clamp(0.08, 1.0);
        let mut st = state.lock().unwrap();
        st.smooth_yaw = st.smooth_yaw * (1.0 - alpha) + raw_dx * alpha;
        st.smooth_pitch = st.smooth_pitch * (1.0 - alpha) + raw_dy * alpha;
        (st.smooth_yaw, st.smooth_pitch)
    } else {
        (raw_dx, raw_dy)
    };

    if out_dx.abs() < 0.02 && out_dy.abs() < 0.02 {
        return;
    }

    let (ot_enabled, ot_pose) = {
        let mut st = state.lock().unwrap();
        st.ot_pose[3] = (st.ot_pose[3] + out_dx as f64).clamp(-175.0, 175.0);
        st.ot_pose[4] = (st.ot_pose[4] + out_dy as f64).clamp(-85.0, 85.0);
        (st.opentrack_enabled, st.ot_pose)
    };
    if ot_enabled {
        send_opentrack_packet(ot_pose);
        return;
    }

    if mem.write_cam_rot_delta(state, out_dx, out_dy) {
        return;
    }
    if cam_mode == "DRIVING_FREELOOK" && connected && !rmb_held {
        InputController::set_right_mouse_hold(true);
        state.lock().unwrap().rmb_held = true;
    }
    input.send_camera_delta(state, out_dx, out_dy, false);
}

fn handle_sensor_packet(
    pkt: &[u8],
    state: &SharedState,
    input: &Arc<InputController>,
    mem: &MemoryBridge,
) {
    if pkt.len() == 8 && &pkt[0..4] == b"ZOM\0" {
        let delta = f32::from_be_bytes([pkt[4], pkt[5], pkt[6], pkt[7]]);
        if delta.abs() > 0.01 && InputController::is_fh6_foreground(state) {
            let up = delta > 0.0;
            let cam_mode = state.lock().unwrap().cam_mode.clone();
            if cam_mode == "XBOX_CONTROLLER" && input.xbox_ready {
                let inp = Arc::clone(input);
                std::thread::spawn(move || inp.tap_dpad_zoom(up));
            } else {
                InputController::send_mouse_wheel(if up { 120 } else { -120 });
            }
        }
    } else if pkt.len() == 8 {
        let yaw = f32::from_be_bytes([pkt[0], pkt[1], pkt[2], pkt[3]]);
        let pitch = f32::from_be_bytes([pkt[4], pkt[5], pkt[6], pkt[7]]);
        process_sensor_input(state, input, mem, yaw, pitch, "gyro", true);
    } else if pkt.len() == 12 && &pkt[0..4] == b"ROL\0" {
        let roll_deg = f32::from_be_bytes([pkt[4], pkt[5], pkt[6], pkt[7]]);
        let (ot_on, roll_on, ot_pose) = {
            let mut st = state.lock().unwrap();
            st.ot_pose[5] = (roll_deg as f64).clamp(-60.0, 60.0);
            (st.opentrack_enabled, st.roll_mode, st.ot_pose)
        };
        if ot_on {
            send_opentrack_packet(ot_pose);
        } else if roll_on && InputController::is_fh6_foreground(state) && roll_deg.abs() > 8.0 {
            let vk = if roll_deg > 0.0 { 0x45 } else { 0x51 };
            std::thread::spawn(move || {
                InputController::tap_hardware_key(vk, 22);
            });
        }
    } else if pkt.len() == 16 && &pkt[0..4] == b"OTR\0" {
        let yaw = f32::from_be_bytes([pkt[4], pkt[5], pkt[6], pkt[7]]);
        let pitch = f32::from_be_bytes([pkt[8], pkt[9], pkt[10], pkt[11]]);
        let roll = f32::from_be_bytes([pkt[12], pkt[13], pkt[14], pkt[15]]);
        let (ot_on, ot_pose) = {
            let mut st = state.lock().unwrap();
            st.ot_pose[3] = (yaw as f64).clamp(-175.0, 175.0);
            st.ot_pose[4] = (pitch as f64).clamp(-85.0, 85.0);
            st.ot_pose[5] = (roll as f64).clamp(-60.0, 60.0);
            (st.opentrack_enabled, st.ot_pose)
        };
        if ot_on {
            send_opentrack_packet(ot_pose);
        }
    } else if pkt.len() == 16 && &pkt[0..4] == b"WLK\0" {
        let x = f32::from_be_bytes([pkt[4], pkt[5], pkt[6], pkt[7]]);
        let y = f32::from_be_bytes([pkt[8], pkt[9], pkt[10], pkt[11]]);
        let z = f32::from_be_bytes([pkt[12], pkt[13], pkt[14], pkt[15]]);
        input.apply_walk_stick(state, x, y, z);
    } else if pkt.len() == 24 && &pkt[0..4] == b"AR6\0" {
        let vx = f32::from_be_bytes([pkt[4], pkt[5], pkt[6], pkt[7]]);
        let vy = f32::from_be_bytes([pkt[8], pkt[9], pkt[10], pkt[11]]);
        let vz = f32::from_be_bytes([pkt[12], pkt[13], pkt[14], pkt[15]]);
        let dyaw = f32::from_be_bytes([pkt[16], pkt[17], pkt[18], pkt[19]]);
        let dpitch = f32::from_be_bytes([pkt[20], pkt[21], pkt[22], pkt[23]]);
        let ot_on = {
            let mut st = state.lock().unwrap();
            if st.opentrack_enabled {
                st.ot_pose[0] = (st.ot_pose[0] + (vx as f64) * 1.2).clamp(-45.0, 45.0);
                st.ot_pose[1] = (st.ot_pose[1] + (vy as f64) * 1.2).clamp(-35.0, 35.0);
                st.ot_pose[2] = (st.ot_pose[2] + (vz as f64) * 1.2).clamp(-45.0, 45.0);
                true
            } else {
                false
            }
        };
        if ot_on {
            let pose = state.lock().unwrap().ot_pose;
            send_opentrack_packet(pose);
        } else {
            input.apply_walk_stick(state, vx, -vz, vy);
            // Distance-aware orbit is already included in AR6 dyaw on Android; avoid double-orbit on PC
            state.lock().unwrap().track_strafe_x = 0.0;
            if vx.abs() > 0.05 || vy.abs() > 0.05 || vz.abs() > 0.05 {
                mem.write_cam_xyz_delta(state, vx * 0.04, vy * 0.04, vz * 0.04);
            }
        }
        if dyaw.abs() > 0.02 || dpitch.abs() > 0.02 {
            process_sensor_input(state, input, mem, dyaw, dpitch, "gyro", true);
        }
    }
}

pub fn run_discovery_beacon(state: SharedState, local_ip: String, port: u16) {
    let Ok(sock) = UdpSocket::bind("0.0.0.0:0") else {
        return;
    };
    let _ = sock.set_broadcast(true);
    let msg = format!("DENZ_PC|{local_ip}|5000");
    while state.lock().unwrap().running {
        let _ = sock.send_to(msg.as_bytes(), ("255.255.255.255", port));
        std::thread::sleep(Duration::from_millis(1500));
    }
}

pub fn run_udp_sensor_loop(
    state: SharedState,
    input: Arc<InputController>,
    mem: Arc<MemoryBridge>,
    port: u16,
) {
    let Ok(sock) = UdpSocket::bind(("0.0.0.0", port)) else {
        return;
    };
    let _ = sock.set_read_timeout(Some(Duration::from_millis(500)));
    let mut buf = [0u8; 256];
    while state.lock().unwrap().running {
        if let Ok((n, _)) = sock.recv_from(&mut buf) {
            handle_sensor_packet(&buf[..n], &state, &input, &mem);
        }
    }
}

pub fn run_tcp_sensor_server(
    state: SharedState,
    input: Arc<InputController>,
    mem: Arc<MemoryBridge>,
    port: u16,
) {
    let Ok(srv) = TcpListener::bind(("0.0.0.0", port)) else {
        return;
    };
    let _ = srv.set_nonblocking(true);
    while state.lock().unwrap().running {
        let Ok((mut client, _)) = srv.accept() else {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        };
        let st = Arc::clone(&state);
        let inp = Arc::clone(&input);
        let m = Arc::clone(&mem);
        std::thread::spawn(move || {
            handle_tcp_client(&mut client, &st, &inp, &m);
        });
    }
}

fn handle_tcp_client(
    conn: &mut TcpStream,
    state: &SharedState,
    input: &Arc<InputController>,
    mem: &MemoryBridge,
) {
    let _ = conn.set_nodelay(true);
    let _ = conn.set_nonblocking(false);
    let _ = conn.set_read_timeout(Some(Duration::from_secs(2)));
    while state.lock().unwrap().running {
        let mut hdr = [0u8; 4];
        if conn.read_exact(&mut hdr).is_err() {
            break;
        }
        let plen = u32::from_be_bytes(hdr) as usize;
        if plen == 0 || plen > 256 {
            break;
        }
        let mut pkt = vec![0u8; plen];
        if conn.read_exact(&mut pkt).is_err() {
            break;
        }
        handle_sensor_packet(&pkt, state, input, mem);
    }
}

fn find_apk_path() -> Option<PathBuf> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));
    for cand in [
        exe_dir.join("denz.apk"),
        exe_dir.join("android\\denz.apk"),
        exe_dir.join("..\\android\\denz.apk"),
        PathBuf::from(r"C:\Users\black\Downloads\fh6 freecam\android\denz.apk"),
    ] {
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

pub fn run_http_server(
    state: SharedState,
    input: Arc<InputController>,
    mem: Arc<MemoryBridge>,
    stream: Arc<StreamController>,
    port: u16,
) {
    let Ok(server) = Server::http(("0.0.0.0", port)) else {
        return;
    };
    for mut req in server.incoming_requests() {
        if !state.lock().unwrap().running {
            break;
        }
        let url = req.url().to_string();
        let method = req.method().clone();
        let mut body = String::new();
        if method == Method::Post {
            let _ = req.as_reader().read_to_string(&mut body);
        }
        let json_val: Value = serde_json::from_str(&body).unwrap_or(Value::Null);

        let resp_json = match (method, url.as_str()) {
            (Method::Get, "/state") => {
                let snap = state.lock().unwrap().snapshot();
                serde_json::to_string(&snap).unwrap_or_else(|_| "{\"ok\":true}".into())
            }
            (Method::Get, "/app_version") => serde_json::json!({
                "version_code": APP_VERSION_CODE,
                "version_name": APP_VERSION_NAME,
                "apk_available": find_apk_path().is_some(),
                "has_apk": find_apk_path().is_some(),
            })
            .to_string(),
            (Method::Get, "/app_download") | (Method::Get, "/download_apk") => {
                if let Some(apk) = find_apk_path() {
                    if let Ok(bytes) = std::fs::read(&apk) {
                        let hdr = Header::from_bytes("Content-Type", "application/vnd.android.package-archive").unwrap();
                        let _ = req.respond(Response::from_data(bytes).with_header(hdr));
                        continue;
                    }
                }
                let _ = req.respond(Response::from_string("APK not found").with_status_code(404));
                continue;
            }
            (Method::Post, "/sensor") => {
                let yaw = json_val["yaw"].as_f64().unwrap_or(0.0) as f32;
                let pitch = json_val["pitch"].as_f64().unwrap_or(0.0) as f32;
                let src = json_val["source"].as_str().unwrap_or("touch");
                let active = json_val["active"].as_bool().unwrap_or(false);
                process_sensor_input(&state, &input, &mem, yaw, pitch, src, active);
                "{\"ok\":true}".to_string()
            }
            (Method::Post, "/walk_stick") => {
                let seq = json_val["seq"].as_i64().unwrap_or(0);
                let x = json_val["x"].as_f64().unwrap_or(0.0) as f32;
                let y = json_val["y"].as_f64().unwrap_or(0.0) as f32;
                let z = json_val["z"].as_f64().unwrap_or(0.0) as f32;
                let mut skip = false;
                {
                    let mut st = state.lock().unwrap();
                    if seq > 0 && st.last_walk_seq > seq && (st.last_walk_seq - seq) < 50 {
                        skip = true;
                    } else if seq > 0 {
                        st.last_walk_seq = seq;
                    }
                }
                if !skip {
                    input.apply_walk_stick(&state, x, y, z);
                }
                "{\"ok\":true}".to_string()
            }
            (Method::Post, "/cmd") => {
                handle_cmd(&json_val, &state, &input, &mem, &stream);
                let snap = state.lock().unwrap().snapshot();
                serde_json::to_string(&snap).unwrap_or_else(|_| "{\"ok\":true}".into())
            }
            _ => "{\"ok\":true,\"app\":\"denz-rust\"}".to_string(),
        };

        let hdr = Header::from_bytes("Content-Type", "application/json").unwrap();
        let _ = req.respond(Response::from_string(resp_json).with_header(hdr));
    }
}

fn handle_cmd(
    data: &Value,
    state: &SharedState,
    input: &Arc<InputController>,
    mem: &MemoryBridge,
    stream: &StreamController,
) {
    let action = data["action"].as_str().unwrap_or("");
    match action {
        "toggle_hud" => mem.toggle_fh6_hud(state),
        "toggle_walk" => {
            let mut st = state.lock().unwrap();
            st.walk_mode = !st.walk_mode;
        }
        "set_walk_source" => {
            let src = data["source"].as_str().unwrap_or("HYBRID").to_uppercase();
            if matches!(src.as_str(), "HYBRID" | "AR" | "STEP" | "OFF") {
                state.lock().unwrap().walk_source = src;
            }
        }
        "cycle_walk_source" => {
            let mut st = state.lock().unwrap();
            st.walk_source = match st.walk_source.as_str() {
                "HYBRID" => "AR",
                "AR" => "STEP",
                "STEP" => "OFF",
                _ => "HYBRID",
            }
            .to_string();
        }
        "toggle_track" => {
            let mut st = state.lock().unwrap();
            st.track_mode = !st.track_mode;
        }
        "toggle_steady" => {
            let mut st = state.lock().unwrap();
            st.steady_mode = !st.steady_mode;
            st.gyro_smoothing = if st.steady_mode { 0.48 } else { 0.10 };
        }
        "toggle_roll" => {
            let mut st = state.lock().unwrap();
            st.roll_mode = !st.roll_mode;
        }
        "height_up" | "height_down" => {
            let up = action == "height_up";
            let (cam_y, cam_mode) = {
                let st = state.lock().unwrap();
                (st.cam_y_addr, st.cam_mode.clone())
            };
            if cam_y != 0 {
                mem.write_cam_xyz_delta(state, 0.0, if up { 0.28 } else { -0.28 }, 0.0);
            } else if cam_mode == "XBOX_CONTROLLER" && input.xbox_ready {
                let inp = Arc::clone(input);
                std::thread::spawn(move || inp.pulse_trigger(up));
            } else {
                InputController::tap_hardware_key(if up { 0x45 } else { 0x51 }, 80);
            }
        }
        "toggle_stream" => {
            let mut st = state.lock().unwrap();
            st.stream_enabled = !st.stream_enabled;
        }
        "toggle_record" => {
            stream.toggle_pc_recording(state);
        }
        "set_stream_orient" => {
            let orient = data["orient"].as_str().unwrap_or("portrait");
            if orient == "portrait" || orient == "landscape" {
                let changed = {
                    let mut st = state.lock().unwrap();
                    if st.stream_orient != orient {
                        st.stream_orient = orient.to_string();
                        true
                    } else {
                        false
                    }
                };
                if changed {
                    stream.trigger_restart(state);
                }
            }
        }
        "set_stream_quality" | "set_stream_config" => {
            let res = data["res"].as_str().unwrap_or("");
            let fps = data["fps"].as_u64().unwrap_or(0) as u32;
            let mut changed = false;
            {
                let mut st = state.lock().unwrap();
                if matches!(res, "720P" | "1080P" | "2K") && st.stream_res != res {
                    st.stream_res = res.to_string();
                    changed = true;
                }
                if matches!(fps, 30 | 60 | 120) && st.stream_fps != fps {
                    st.stream_fps = fps;
                    changed = true;
                }
            }
            if changed {
                stream.trigger_restart(state);
            }
        }
        "set_preset" => {
            let p = data["preset"].as_str().unwrap_or("FREE");
            input.apply_camera_preset(state, p);
        }
        "set_shoot_preset" => {
            let sp = data["preset"].as_str().unwrap_or("HANDHELD").to_uppercase();
            if matches!(sp.as_str(), "CINEMATIC" | "DRIFT" | "HANDHELD") {
                let mut st = state.lock().unwrap();
                st.shoot_preset = sp.clone();
                match sp.as_str() {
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
        "set_mode" => {
            let m = data["mode"].as_str().unwrap_or("");
            if matches!(m, "XBOX_CONTROLLER" | "PHOTO_DRONE" | "DRIVING_FREELOOK") {
                let final_m = if m == "XBOX_CONTROLLER" && !input.xbox_ready {
                    "PHOTO_DRONE"
                } else {
                    m
                };
                let was_rmb = {
                    let mut st = state.lock().unwrap();
                    st.cam_mode = final_m.to_string();
                    let r = st.rmb_held;
                    if r && final_m != "DRIVING_FREELOOK" {
                        st.rmb_held = false;
                    }
                    r
                };
                input.release_all_arrow_keys();
                if was_rmb && final_m != "DRIVING_FREELOOK" {
                    InputController::set_right_mouse_hold(false);
                }
            }
        }
        "set_sens" => {
            let mult = data["mult"].as_f64().unwrap_or(1.0) as f32;
            state.lock().unwrap().gyro_sensitivity = (6.0 * mult).clamp(1.0, 25.0);
        }
        "set_config" => {
            let mut st = state.lock().unwrap();
            if let Some(gs) = data["gyro_smoothing"].as_f64() {
                st.gyro_smoothing = (gs as f32).clamp(0.0, 0.85);
            }
        }
        "zoom_in" | "zoom_out" => {
            let up = action == "zoom_in";
            let cam_mode = state.lock().unwrap().cam_mode.clone();
            if cam_mode == "XBOX_CONTROLLER" && input.xbox_ready {
                let inp = Arc::clone(input);
                std::thread::spawn(move || inp.tap_dpad_zoom(up));
            } else {
                InputController::send_mouse_wheel(if up { 120 } else { -120 });
            }
        }
        "recenter" => {
            {
                let mut st = state.lock().unwrap();
                st.smooth_yaw = 0.0;
                st.smooth_pitch = 0.0;
                st.ot_pose = [0.0; 6];
                if st.opentrack_enabled {
                    send_opentrack_packet(st.ot_pose);
                }
            }
            input.recenter_sticks();
        }
        "set_game_profile" => {
            let p = data["profile"].as_str().unwrap_or("FH6").to_uppercase();
            if matches!(p.as_str(), "FH6" | "ASSETTO_CORSA" | "BUS_SIM" | "GENERIC") {
                let mut st = state.lock().unwrap();
                st.game_profile = p.clone();
                st.opentrack_enabled = matches!(p.as_str(), "ASSETTO_CORSA" | "BUS_SIM");
                st.ot_pose = [0.0; 6];
                st.save_config();
            }
        }
        "toggle_opentrack" => {
            let mut st = state.lock().unwrap();
            st.opentrack_enabled = !st.opentrack_enabled;
            st.ot_pose = [0.0; 6];
            st.save_config();
        }
        "usb_tunnel" => {
            StreamController::start_usb_tunnel(state);
        }
        _ => {}
    }
}

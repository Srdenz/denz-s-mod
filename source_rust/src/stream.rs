use std::io::Read;
use std::io::Write;
use std::net::{SocketAddr, TcpListener, UdpSocket};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};

use crate::audio_win::capture_wasapi_pcm_loop;
use crate::state::SharedState;

const CREATE_NO_WINDOW: u32 = 0x08000000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VideoEncoder {
    Amf,
    Nvenc,
    Qsv,
    X264,
}

static DETECTED_ENCODER: OnceLock<VideoEncoder> = OnceLock::new();

pub struct StreamController {
    tcp_proc: Mutex<Option<Child>>,
    udp_proc: Mutex<Option<Child>>,
    active_client_running: Mutex<bool>,
    rec_session: Mutex<Option<(u64, Arc<AtomicBool>)>>,
    rec_proc: Arc<Mutex<Option<(u64, Child)>>>,
    rec_seq: Arc<AtomicU64>,
}

impl StreamController {
    pub fn new() -> Arc<Self> {
        std::thread::spawn(|| {
            if let Some(ff) = Self::find_ffmpeg() {
                Self::detect_encoder(&ff);
            }
        });
        Arc::new(Self {
            tcp_proc: Mutex::new(None),
            udp_proc: Mutex::new(None),
            active_client_running: Mutex::new(false),
            rec_session: Mutex::new(None),
            rec_proc: Arc::new(Mutex::new(None)),
            rec_seq: Arc::new(AtomicU64::new(0)),
        })
    }

    pub fn find_ffmpeg() -> Option<PathBuf> {
        if let Ok(output) = Command::new("where.exe")
            .arg("ffmpeg")
            .creation_flags(CREATE_NO_WINDOW)
            .output()
        {
            if output.status.success() {
                if let Some(line) = String::from_utf8_lossy(&output.stdout).lines().next() {
                    let p = PathBuf::from(line.trim());
                    if p.is_file() {
                        return Some(p);
                    }
                }
            }
        }
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            let root = PathBuf::from(local).join("Microsoft\\WinGet\\Packages");
            if let Some(found) = Self::walk_find(&root, "ffmpeg.exe", 4) {
                return Some(found);
            }
        }
        None
    }

    pub fn find_adb() -> Option<PathBuf> {
        if let Ok(output) = Command::new("where.exe")
            .arg("adb")
            .creation_flags(CREATE_NO_WINDOW)
            .output()
        {
            if output.status.success() {
                if let Some(line) = String::from_utf8_lossy(&output.stdout).lines().next() {
                    let p = PathBuf::from(line.trim());
                    if p.is_file() {
                        return Some(p);
                    }
                }
            }
        }
        let c_adb = PathBuf::from(r"C:\Android\Sdk\platform-tools\adb.exe");
        if c_adb.is_file() {
            return Some(c_adb);
        }
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            let p = PathBuf::from(local).join("Android\\Sdk\\platform-tools\\adb.exe");
            if p.is_file() {
                return Some(p);
            }
        }
        None
    }

    fn walk_find(dir: &PathBuf, target: &str, depth: u8) -> Option<PathBuf> {
        if depth == 0 {
            return None;
        }
        let entries = std::fs::read_dir(dir).ok()?;
        for e in entries.flatten() {
            let p = e.path();
            if p.is_file() && p.file_name().and_then(|n| n.to_str()) == Some(target) {
                return Some(p);
            }
            if p.is_dir() {
                if let Some(found) = Self::walk_find(&p, target, depth - 1) {
                    return Some(found);
                }
            }
        }
        None
    }

    pub fn start_usb_tunnel(state: &SharedState) -> (bool, String) {
        let Some(adb) = Self::find_adb() else {
            state.lock().unwrap().usb_tunnel_active = false;
            return (false, "adb.exe not found".to_string());
        };
        for port in [5000u16, 5006, 5007, 5008] {
            let out = Command::new(&adb)
                .args(["reverse", &format!("tcp:{port}"), &format!("tcp:{port}")])
                .creation_flags(CREATE_NO_WINDOW)
                .output();
            match out {
                Ok(res) if res.status.success() => {}
                Ok(res) => {
                    let err = String::from_utf8_lossy(&res.stderr).trim().to_string();
                    let out_s = String::from_utf8_lossy(&res.stdout).trim().to_string();
                    state.lock().unwrap().usb_tunnel_active = false;
                    return (
                        false,
                        if !err.is_empty() { err } else if !out_s.is_empty() { out_s } else { "No USB device".to_string() },
                    );
                }
                Err(e) => {
                    state.lock().unwrap().usb_tunnel_active = false;
                    return (false, e.to_string());
                }
            }
        }
        let mut st = state.lock().unwrap();
        st.usb_tunnel_active = true;
        st.usb_status_text = "USB TUNNEL READY (5000/5006/5007/5008)".to_string();
        (true, "USB TUNNEL READY (5000/5006/5007/5008)".to_string())
    }

    pub fn trigger_restart(&self, state: &SharedState) {
        state.lock().unwrap().stream_restart = true;
        if let Some(mut child) = self.tcp_proc.lock().unwrap().take() {
            let _ = child.kill();
        }
        if let Some(mut child) = self.udp_proc.lock().unwrap().take() {
            let _ = child.kill();
        }
    }

    pub fn encoder_label() -> &'static str {
        match DETECTED_ENCODER.get() {
            Some(VideoEncoder::Amf) => "AMD AMF",
            Some(VideoEncoder::Nvenc) => "NVIDIA NVENC",
            Some(VideoEncoder::Qsv) => "Intel QSV",
            Some(VideoEncoder::X264) => "CPU x264",
            None => "AUTO",
        }
    }

    fn detect_encoder(ffmpeg_exe: &PathBuf) -> VideoEncoder {
        *DETECTED_ENCODER.get_or_init(|| {
            for (enc_name, variant) in [
                ("h264_amf", VideoEncoder::Amf),
                ("h264_nvenc", VideoEncoder::Nvenc),
                ("h264_qsv", VideoEncoder::Qsv),
            ] {
                let ok = Command::new(ffmpeg_exe)
                    .args([
                        "-hide_banner",
                        "-loglevel",
                        "error",
                        "-f",
                        "lavfi",
                        "-i",
                        "color=c=black:s=256x256:d=0.1",
                        "-vf",
                        "format=nv12",
                        "-frames:v",
                        "1",
                        "-c:v",
                        enc_name,
                        "-f",
                        "null",
                        "-",
                    ])
                    .creation_flags(CREATE_NO_WINDOW)
                    .output()
                    .map(|o| o.status.success())
                    .unwrap_or(false);
                if ok {
                    return variant;
                }
            }
            VideoEncoder::X264
        })
    }

    fn build_ffmpeg_args(state: &SharedState, use_ddagrab: bool, enc: VideoEncoder) -> Vec<String> {
        let (sw, sh) = unsafe {
            (
                GetSystemMetrics(SM_CXSCREEN).max(640),
                GetSystemMetrics(SM_CYSCREEN).max(480),
            )
        };
        let (fps, res, is_land) = {
            let st = state.lock().unwrap();
            (
                st.stream_fps,
                st.stream_res.clone(),
                st.stream_orient == "landscape",
            )
        };

        let (tw, th, br, cw, cx) = if is_land {
            let (w, h, b) = match res.as_str() {
                "720P" => (1280, 720, "4M"),
                "1080P" => (1920, 1080, "6M"),
                _ => (2560, 1440, "9M"),
            };
            (w, h, b, 0, 0)
        } else {
            let (w, h, b) = match res.as_str() {
                "720P" => (540, 720, "3500k"),
                "1080P" => (810, 1080, "5M"),
                _ => (1080, 1440, "7500k"),
            };
            let cw = (((sw.min((sh as f32 * 0.75) as i32)) / 2) * 2).max(2);
            let cx = ((sw - cw) / 2).max(0);
            (w, h, b, cw, cx)
        };

        let mut args = vec![
            "-hide_banner".into(),
            "-loglevel".into(),
            "error".into(),
            "-fflags".into(),
            "nobuffer+flush_packets".into(),
            "-avioflags".into(),
            "direct".into(),
            "-max_delay".into(),
            "0".into(),
        ];

        if use_ddagrab {
            args.extend(["-f".into(), "lavfi".into()]);
            if is_land {
                args.extend(["-i".into(), format!("ddagrab=framerate={fps}:draw_mouse=0")]);
                if enc == VideoEncoder::Amf {
                    if !(res == "2K" && sw == 2560 && sh == 1440) {
                        args.extend(["-vf".into(), format!("vpp_amf=w={tw}:h={th}:format=nv12")]);
                    }
                } else {
                    args.extend([
                        "-vf".into(),
                        format!("hwdownload,format=bgra,scale={tw}:{th}:flags=bilinear,format=yuv420p"),
                    ]);
                }
            } else if enc == VideoEncoder::Amf {
                args.extend([
                    "-i".into(),
                    format!("ddagrab=framerate={fps}:draw_mouse=0:video_size={cw}x{sh}:offset_x={cx}:offset_y=0"),
                    "-vf".into(),
                    format!("vpp_amf=w={tw}:h={th}:format=nv12"),
                ]);
            } else {
                args.extend([
                    "-i".into(),
                    format!("ddagrab=framerate={fps}:draw_mouse=0:video_size={cw}x{sh}:offset_x={cx}:offset_y=0"),
                    "-vf".into(),
                    format!("hwdownload,format=bgra,scale={tw}:{th}:flags=bilinear,format=yuv420p"),
                ]);
            }
        } else {
            args.extend([
                "-f".into(),
                "gdigrab".into(),
                "-framerate".into(),
                fps.to_string(),
                "-draw_mouse".into(),
                "0".into(),
            ]);
            if !is_land {
                args.extend([
                    "-offset_x".into(),
                    cx.to_string(),
                    "-offset_y".into(),
                    "0".into(),
                    "-video_size".into(),
                    format!("{cw}x{sh}"),
                ]);
            }
            args.extend([
                "-i".into(),
                "desktop".into(),
                "-vf".into(),
                format!("scale={tw}:{th}:flags=bilinear,format=yuv420p"),
            ]);
        }

        let gop = (fps / 2).max(30);
        match enc {
            VideoEncoder::Amf => {
                args.extend([
                    "-c:v".into(),
                    "h264_amf".into(),
                    "-usage".into(),
                    "ultralowlatency".into(),
                    "-quality".into(),
                    "speed".into(),
                    "-rc".into(),
                    "cbr".into(),
                ]);
            }
            VideoEncoder::Nvenc => {
                args.extend([
                    "-c:v".into(),
                    "h264_nvenc".into(),
                    "-preset".into(),
                    "p1".into(),
                    "-tune".into(),
                    "ull".into(),
                    "-rc".into(),
                    "cbr".into(),
                ]);
            }
            VideoEncoder::Qsv => {
                args.extend([
                    "-c:v".into(),
                    "h264_qsv".into(),
                    "-preset".into(),
                    "veryfast".into(),
                ]);
            }
            VideoEncoder::X264 => {
                args.extend([
                    "-c:v".into(),
                    "libx264".into(),
                    "-preset".into(),
                    "ultrafast".into(),
                    "-tune".into(),
                    "zerolatency".into(),
                ]);
            }
        }
        args.extend([
            "-b:v".into(),
            br.into(),
            "-maxrate".into(),
            br.into(),
            "-bufsize".into(),
            "250k".into(),
            "-g".into(),
            gop.to_string(),
            "-bf".into(),
            "0".into(),
            "-flags".into(),
            "low_delay".into(),
            "-flush_packets".into(),
            "1".into(),
            "-f".into(),
            "h264".into(),
            "pipe:1".into(),
        ]);
        args
    }

    pub fn run_h264_server(self: Arc<Self>, state: SharedState, port: u16) {
        let Some(ffmpeg_exe) = Self::find_ffmpeg() else {
            return;
        };
        let enc = Self::detect_encoder(&ffmpeg_exe);
        let addr: SocketAddr = ([0, 0, 0, 0], port).into();
        let Ok(srv) = TcpListener::bind(addr) else {
            return;
        };
        let _ = srv.set_nonblocking(true);

        while state.lock().unwrap().running {
            let Ok((mut client, _)) = srv.accept() else {
                std::thread::sleep(Duration::from_millis(50));
                continue;
            };
            let _ = client.set_nodelay(true);
            let _ = client.set_nonblocking(false);
            let _ = client.set_write_timeout(Some(Duration::from_secs(2)));

            *self.active_client_running.lock().unwrap() = true;
            let mut use_ddagrab = true;

            while state.lock().unwrap().running && state.lock().unwrap().stream_enabled {
                state.lock().unwrap().stream_restart = false;
                let args = Self::build_ffmpeg_args(&state, use_ddagrab, enc);
                let Ok(mut child) = Command::new(&ffmpeg_exe)
                    .args(&args)
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .creation_flags(CREATE_NO_WINDOW)
                    .spawn()
                else {
                    break;
                };

                let mut stdout = child.stdout.take().unwrap();
                *self.tcp_proc.lock().unwrap() = Some(child);

                let mut buf = [0u8; 16384];
                let mut bytes_sent = 0usize;
                let mut client_ok = true;

                while state.lock().unwrap().running
                    && state.lock().unwrap().stream_enabled
                    && !state.lock().unwrap().stream_restart
                {
                    match stdout.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            if client.write_all(&buf[..n]).is_err() {
                                client_ok = false;
                                break;
                            }
                            bytes_sent += n;
                        }
                        Err(_) => break,
                    }
                }

                if let Some(mut c) = self.tcp_proc.lock().unwrap().take() {
                    let _ = c.kill();
                    let _ = c.wait();
                }

                if !client_ok {
                    break;
                }
                if state.lock().unwrap().stream_restart {
                    continue;
                }
                if bytes_sent == 0 && use_ddagrab {
                    use_ddagrab = false;
                } else {
                    break;
                }
            }
            *self.active_client_running.lock().unwrap() = false;
        }
    }

    pub fn run_udp_h264_server(self: Arc<Self>, state: SharedState, port: u16) {
        let Some(ffmpeg_exe) = Self::find_ffmpeg() else {
            return;
        };
        let enc = Self::detect_encoder(&ffmpeg_exe);
        let Ok(sock) = UdpSocket::bind(("0.0.0.0", port)) else {
            return;
        };
        let _ = sock.set_read_timeout(Some(Duration::from_millis(50)));
        let peer: Arc<Mutex<Option<(SocketAddr, Instant)>>> = Arc::new(Mutex::new(None));

        let sock_recv = match sock.try_clone() {
            Ok(s) => s,
            Err(_) => return,
        };
        let peer_recv = Arc::clone(&peer);
        let state_recv = Arc::clone(&state);
        std::thread::spawn(move || {
            let mut buf = [0u8; 64];
            while state_recv.lock().unwrap().running {
                if let Ok((n, src)) = sock_recv.recv_from(&mut buf) {
                    if n >= 4 && &buf[0..4] == b"VID\0" {
                        *peer_recv.lock().unwrap() = Some((src, Instant::now()));
                    }
                }
            }
        });

        while state.lock().unwrap().running {
            let target = {
                let guard = peer.lock().unwrap();
                guard.and_then(|(addr, ts)| {
                    if ts.elapsed() < Duration::from_secs(4) {
                        Some(addr)
                    } else {
                        None
                    }
                })
            };
            let Some(_) = target else {
                std::thread::sleep(Duration::from_millis(50));
                continue;
            };
            if !state.lock().unwrap().stream_enabled {
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }

            let mut use_ddagrab = true;
            let mut nal_id: u32 = 1;
            while state.lock().unwrap().running && state.lock().unwrap().stream_enabled {
                let active_peer = peer.lock().unwrap().and_then(|(addr, ts)| {
                    if ts.elapsed() < Duration::from_secs(4) { Some(addr) } else { None }
                });
                if active_peer.is_none() {
                    break;
                }
                state.lock().unwrap().stream_restart = false;
                let args = Self::build_ffmpeg_args(&state, use_ddagrab, enc);
                let Ok(mut child) = Command::new(&ffmpeg_exe)
                    .args(&args)
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .creation_flags(CREATE_NO_WINDOW)
                    .spawn()
                else {
                    break;
                };
                let mut stdout = child.stdout.take().unwrap();
                *self.udp_proc.lock().unwrap() = Some(child);

                let mut read_buf = [0u8; 8192];
                let mut nal_acc: Vec<u8> = Vec::with_capacity(65536);
                let mut zero_count = 0u32;
                let mut has_start = false;
                let mut bytes_sent = 0usize;

                while state.lock().unwrap().running
                    && state.lock().unwrap().stream_enabled
                    && !state.lock().unwrap().stream_restart
                {
                    let Some(dest) = peer.lock().unwrap().and_then(|(addr, ts)| {
                        if ts.elapsed() < Duration::from_secs(4) { Some(addr) } else { None }
                    }) else {
                        break;
                    };
                    let n = match stdout.read(&mut read_buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => n,
                    };
                    bytes_sent += n;
                    let mut slice_start = 0usize;
                    for i in 0..n {
                        let b = read_buf[i];
                        if b == 0 {
                            zero_count += 1;
                        } else if b == 1 && zero_count >= 2 {
                            let sc_len = if zero_count >= 3 { 4 } else { 3 };
                            if i + 1 > slice_start {
                                nal_acc.extend_from_slice(&read_buf[slice_start..=i]);
                            }
                            slice_start = i + 1;
                            if has_start && nal_acc.len() > sc_len {
                                let nal = &nal_acc[..nal_acc.len() - sc_len];
                                Self::send_udp_nal(&sock, dest, nal_id, nal);
                                nal_id = nal_id.wrapping_add(1);
                            }
                            nal_acc.clear();
                            if sc_len == 4 {
                                nal_acc.push(0);
                            }
                            nal_acc.extend_from_slice(&[0, 0, 1]);
                            has_start = true;
                            zero_count = 0;
                        } else {
                            zero_count = 0;
                        }
                    }
                    if slice_start < n {
                        nal_acc.extend_from_slice(&read_buf[slice_start..n]);
                    }
                }

                if let Some(mut c) = self.udp_proc.lock().unwrap().take() {
                    let _ = c.kill();
                    let _ = c.wait();
                }
                if state.lock().unwrap().stream_restart {
                    continue;
                }
                if bytes_sent == 0 && use_ddagrab {
                    use_ddagrab = false;
                } else {
                    break;
                }
            }
        }
    }

    fn send_udp_nal(sock: &UdpSocket, dest: SocketAddr, nal_id: u32, nal: &[u8]) {
        const MAX_CHUNK: usize = 1300;
        let total = ((nal.len() + MAX_CHUNK - 1) / MAX_CHUNK).max(1) as u16;
        let mut pkt = Vec::with_capacity(10 + MAX_CHUNK);
        for (idx, chunk) in nal.chunks(MAX_CHUNK).enumerate() {
            pkt.clear();
            pkt.extend_from_slice(b"DV");
            pkt.extend_from_slice(&nal_id.to_be_bytes());
            pkt.extend_from_slice(&(idx as u16).to_be_bytes());
            pkt.extend_from_slice(&total.to_be_bytes());
            pkt.extend_from_slice(chunk);
            let _ = sock.send_to(&pkt, dest);
        }
    }

    pub fn stop_all(&self, state: &SharedState) {
        self.trigger_restart(state);
        self.stop_pc_recording_sync(state);
    }

    pub fn stop_pc_recording_sync(&self, state: &SharedState) {
        let prev = self.rec_session.lock().unwrap().take();
        if let Some((sid, flag)) = prev {
            flag.store(false, Ordering::SeqCst);
            state.lock().unwrap().recording = false;
            // Give ffmpeg up to 2.0s to flush and finalize the MP4 cleanly
            for _ in 0..40 {
                let done = {
                    let g = self.rec_proc.lock().unwrap();
                    !matches!(g.as_ref(), Some((id, _)) if *id == sid)
                };
                if done {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            // Only force-kill if it is STILL this exact session
            let stale = {
                let mut g = self.rec_proc.lock().unwrap();
                if matches!(g.as_ref(), Some((id, _)) if *id == sid) {
                    g.take().map(|(_, c)| c)
                } else {
                    None
                }
            };
            if let Some(mut c) = stale {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
    }

    pub fn extract_thumbnail_png(video_path: &PathBuf) -> Option<Vec<u8>> {
        let ffmpeg_exe = Self::find_ffmpeg()?;
        let out = Command::new(&ffmpeg_exe)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-ss",
                "0.5",
                "-i",
                &video_path.to_string_lossy(),
                "-frames:v",
                "1",
                "-vf",
                "scale=640:-2",
                "-f",
                "image2pipe",
                "-vcodec",
                "png",
                "pipe:1",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .ok()?;
        if out.status.success() && !out.stdout.is_empty() {
            Some(out.stdout)
        } else {
            None
        }
    }

    fn build_rec_args(enc: VideoEncoder, fps: u32, use_ddagrab: bool, out_str: &str) -> Vec<String> {
        let mut args: Vec<String> = vec![
            "-y".into(),
            "-hide_banner".into(),
            "-loglevel".into(),
            "error".into(),
            "-fflags".into(),
            "+nobuffer+genpts".into(),
            "-probesize".into(),
            "32".into(),
            "-analyzeduration".into(),
            "0".into(),
        ];
        if use_ddagrab {
            args.extend([
                "-thread_queue_size".into(),
                "16".into(),
                "-f".into(),
                "lavfi".into(),
                "-i".into(),
                format!("ddagrab=framerate={fps}:draw_mouse=0"),
            ]);
        } else {
            args.extend([
                "-thread_queue_size".into(),
                "16".into(),
                "-f".into(),
                "gdigrab".into(),
                "-framerate".into(),
                fps.to_string(),
                "-draw_mouse".into(),
                "0".into(),
                "-i".into(),
                "desktop".into(),
            ]);
        }
        args.extend([
            "-thread_queue_size".into(),
            "32".into(),
            "-probesize".into(),
            "32".into(),
            "-analyzeduration".into(),
            "0".into(),
            "-f".into(),
            "s16le".into(),
            "-ar".into(),
            "48000".into(),
            "-ac".into(),
            "2".into(),
            "-i".into(),
            "pipe:0".into(),
            "-map".into(),
            "0:v:0".into(),
            "-map".into(),
            "1:a:0".into(),
        ]);

        let vf = if use_ddagrab {
            if enc == VideoEncoder::Amf {
                "vpp_amf=format=nv12,setpts=PTS-STARTPTS"
            } else {
                "hwdownload,format=bgra,format=yuv420p,setpts=PTS-STARTPTS"
            }
        } else {
            "format=yuv420p,setpts=PTS-STARTPTS"
        };
        match enc {
            VideoEncoder::Amf => args.extend(["-vf".into(), vf.into(), "-c:v".into(), "h264_amf".into(), "-quality".into(), "speed".into()]),
            VideoEncoder::Nvenc => args.extend(["-vf".into(), vf.into(), "-c:v".into(), "h264_nvenc".into(), "-preset".into(), "p3".into(), "-rc-lookahead".into(), "0".into()]),
            VideoEncoder::Qsv => args.extend(["-vf".into(), vf.into(), "-c:v".into(), "h264_qsv".into(), "-preset".into(), "veryfast".into()]),
            VideoEncoder::X264 => args.extend(["-vf".into(), vf.into(), "-c:v".into(), "libx264".into(), "-preset".into(), "ultrafast".into(), "-tune".into(), "zerolatency".into(), "-rc-lookahead".into(), "0".into(), "-threads".into(), "2".into()]),
        }

        args.extend([
            "-b:v".into(),
            "12M".into(),
            "-c:a".into(),
            "aac".into(),
            "-b:a".into(),
            "192k".into(),
            "-max_muxing_queue_size".into(),
            "64".into(),
            "-flush_packets".into(),
            "1".into(),
            "-shortest".into(),
            "-movflags".into(),
            "+frag_keyframe+empty_moov+default_base_moof".into(),
            "-frag_duration".into(),
            "500000".into(),
            out_str.to_string(),
        ]);
        args
    }

    pub fn toggle_pc_recording(&self, state: &SharedState) {
        if self.rec_session.lock().unwrap().is_some() {
            self.stop_pc_recording_sync(state);
            return;
        }
        // Ensure no lingering previous process before starting a new one
        if let Some((_, mut old)) = self.rec_proc.lock().unwrap().take() {
            let _ = old.kill();
            let _ = old.wait();
        }

        let Some(ffmpeg_exe) = Self::find_ffmpeg() else {
            return;
        };
        let enc = Self::detect_encoder(&ffmpeg_exe);
        let (rec_dir, fps) = {
            let st = state.lock().unwrap();
            (st.rec_dir.clone(), st.stream_fps.min(60))
        };
        let _ = std::fs::create_dir_all(&rec_dir);
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let fname = format!("denz_PC_{ts}.mp4");
        let out_str = PathBuf::from(&rec_dir).join(&fname).to_string_lossy().to_string();

        // Try ddagrab first; if it fails immediately, fall back to gdigrab
        let mut use_ddagrab = true;
        let args = Self::build_rec_args(enc, fps, true, &out_str);
        let mut child = match Command::new(&ffmpeg_exe)
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
        {
            Ok(c) => c,
            Err(_) => {
                use_ddagrab = false;
                let gdi_args = Self::build_rec_args(enc, fps, false, &out_str);
                let Ok(c2) = Command::new(&ffmpeg_exe)
                    .args(&gdi_args)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .creation_flags(CREATE_NO_WINDOW)
                    .spawn()
                else {
                    return;
                };
                c2
            }
        };
        if use_ddagrab {
            std::thread::sleep(Duration::from_millis(250));
            if let Ok(Some(_)) = child.try_wait() {
                let gdi_args = Self::build_rec_args(enc, fps, false, &out_str);
                if let Ok(c2) = Command::new(&ffmpeg_exe)
                    .args(&gdi_args)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .creation_flags(CREATE_NO_WINDOW)
                    .spawn()
                {
                    child = c2;
                }
            }
        }

        let Some(mut stdin) = child.stdin.take() else {
            let _ = child.kill();
            return;
        };
        let sid = self.rec_seq.fetch_add(1, Ordering::SeqCst) + 1;
        *self.rec_proc.lock().unwrap() = Some((sid, child));
        let session_flag = Arc::new(AtomicBool::new(true));
        *self.rec_session.lock().unwrap() = Some((sid, Arc::clone(&session_flag)));
        {
            let mut st = state.lock().unwrap();
            st.recording = true;
            st.rec_file = fname;
        }

        let proc_ref = Arc::clone(&self.rec_proc);
        let st_ref = Arc::clone(state);
        std::thread::spawn(move || {
            let want_audio = st_ref.lock().unwrap().rec_audio;
            let ok = if want_audio {
                capture_wasapi_pcm_loop(
                    || session_flag.load(Ordering::SeqCst),
                    |pcm| stdin.write_all(pcm).is_ok(),
                )
            } else {
                false
            };
            if !ok {
                let silence = [0u8; 480 * 4];
                while session_flag.load(Ordering::SeqCst) {
                    if stdin.write_all(&silence).is_err() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
            drop(stdin);
            // Wait up to 2.0s for ffmpeg to finish flushing cleanly (only touching OUR session id!)
            for _ in 0..40 {
                let done = {
                    let mut g = proc_ref.lock().unwrap();
                    match g.as_mut() {
                        Some((id, c)) if *id == sid => {
                            if c.try_wait().ok().flatten().is_some() {
                                g.take();
                                true
                            } else {
                                false
                            }
                        }
                        _ => true,
                    }
                };
                if done {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            // Only kill if self.rec_proc STILL holds our exact session id (never kill a new session!)
            let mine = {
                let mut g = proc_ref.lock().unwrap();
                if matches!(g.as_ref(), Some((id, _)) if *id == sid) {
                    g.take().map(|(_, c)| c)
                } else {
                    None
                }
            };
            if let Some(mut c) = mine {
                let _ = c.kill();
                let _ = c.wait();
            }
        });
    }
}

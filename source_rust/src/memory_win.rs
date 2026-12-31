use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Diagnostics::Debug::{ReadProcessMemory, WriteProcessMemory};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Memory::{
    VirtualQueryEx, MEMORY_BASIC_INFORMATION, MEM_COMMIT, PAGE_READWRITE,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_VM_OPERATION, PROCESS_VM_READ, PROCESS_VM_WRITE,
};

use crate::input_win::InputController;
use crate::state::SharedState;

pub struct ProcessMemory {
    pub pid: u32,
    handle: HANDLE,
}

unsafe impl Send for ProcessMemory {}
unsafe impl Sync for ProcessMemory {}

impl Drop for ProcessMemory {
    fn drop(&mut self) {
        if !self.handle.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.handle);
            }
        }
    }
}

impl ProcessMemory {
    pub fn attach(pid: u32) -> Option<Self> {
        let access = PROCESS_VM_READ
            | PROCESS_VM_WRITE
            | PROCESS_VM_OPERATION
            | PROCESS_QUERY_INFORMATION;
        let handle = unsafe { OpenProcess(access, false, pid).ok()? };
        if handle.is_invalid() {
            return None;
        }
        Some(Self { pid, handle })
    }

    pub fn read_bytes(&self, addr: usize, len: usize) -> Option<Vec<u8>> {
        let mut buf = vec![0u8; len];
        let mut read = 0usize;
        let ok = unsafe {
            ReadProcessMemory(
                self.handle,
                addr as *const _,
                buf.as_mut_ptr() as *mut _,
                len,
                Some(&mut read),
            )
            .is_ok()
        };
        if ok && read == len {
            Some(buf)
        } else {
            None
        }
    }

    pub fn read_f32(&self, addr: usize) -> Option<f32> {
        let b = self.read_bytes(addr, 4)?;
        Some(f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn write_f32(&self, addr: usize, val: f32) -> bool {
        let bytes = val.to_le_bytes();
        let mut written = 0usize;
        unsafe {
            WriteProcessMemory(
                self.handle,
                addr as *const _,
                bytes.as_ptr() as *const _,
                4,
                Some(&mut written),
            )
            .is_ok()
                && written == 4
        }
    }

    pub fn scan_rw_regions(&self) -> Vec<(usize, usize)> {
        let mut regions = Vec::new();
        let mut addr = 0x10000usize;
        let max_addr = 0x7FFF_FFFF_0000usize;
        while addr < max_addr {
            let mut mbi = MEMORY_BASIC_INFORMATION::default();
            let ret = unsafe {
                VirtualQueryEx(
                    self.handle,
                    Some(addr as *const _),
                    &mut mbi,
                    std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
                )
            };
            if ret == 0 {
                break;
            }
            let next = (mbi.BaseAddress as usize).saturating_add(mbi.RegionSize);
            if mbi.State == MEM_COMMIT
                && mbi.Protect == PAGE_READWRITE
                && mbi.RegionSize > 0
                && mbi.RegionSize <= 32 * 1024 * 1024
            {
                regions.push((mbi.BaseAddress as usize, mbi.RegionSize));
            }
            if next <= addr {
                break;
            }
            addr = next;
        }
        regions
    }
}

pub fn find_game_pid(profile: &str) -> Option<u32> {
    let targets: &[&str] = match profile {
        "FH6" => &["ForzaHorizon6.exe"],
        "ASSETTO_CORSA" => &["acs.exe", "AssettoCorsa.exe"],
        "BUS_SIM" => &[
            "BusSimulator21-Win64-Shipping.exe",
            "BusSimulator18-Win64-Shipping.exe",
        ],
        _ => return None,
    };
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut found = None;
        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
                if targets.iter().any(|t| name.eq_ignore_ascii_case(t)) {
                    found = Some(entry.th32ProcessID);
                    break;
                }
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
        found
    }
}

pub struct MemoryBridge {
    pub pm: Mutex<Option<ProcessMemory>>,
    hud_candidates: Mutex<Vec<usize>>,
    cam_candidates: Mutex<Vec<(usize, f32)>>,
    cam_rot_candidates: Mutex<Vec<(usize, f32)>>,
}

impl MemoryBridge {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            pm: Mutex::new(None),
            hud_candidates: Mutex::new(Vec::new()),
            cam_candidates: Mutex::new(Vec::new()),
            cam_rot_candidates: Mutex::new(Vec::new()),
        })
    }

    pub fn scan_hud_step(&self, state: &SharedState, target_val: f32) {
        let pm_guard = self.pm.lock().unwrap();
        let Some(ref pm) = *pm_guard else {
            state.lock().unwrap().hud_status_text = "Launch ForzaHorizon6.exe first!".to_string();
            return;
        };
        let mut cands = self.hud_candidates.lock().unwrap();
        if cands.is_empty() {
            let mut found = Vec::new();
            let target_bytes = target_val.to_le_bytes();
            for (base, size) in pm.scan_rw_regions() {
                if let Some(buf) = pm.read_bytes(base, size) {
                    let mut i = 0;
                    while i + 4 <= buf.len() {
                        if buf[i..i + 4] == target_bytes {
                            found.push(base + i);
                            if found.len() >= 180_000 {
                                break;
                            }
                        }
                        i += 4;
                    }
                }
                if found.len() >= 180_000 {
                    break;
                }
            }
            *cands = found;
            state.lock().unwrap().hud_status_text =
                format!("Step A: {} matches. Now Pause/Hide HUD & Step B.", cands.len());
        } else {
            let filtered: Vec<usize> = cands
                .iter()
                .copied()
                .filter(|&a| {
                    pm.read_f32(a)
                        .map(|v| (v - target_val).abs() < 0.01)
                        .unwrap_or(false)
                })
                .collect();
            *cands = filtered;
            let mut st = state.lock().unwrap();
            if cands.len() == 1 {
                st.hud_memory_addr = cands[0];
                st.hud_status_text = format!("HUD LOCKED @ 0x{:X}", cands[0]);
                st.save_config();
            } else if cands.is_empty() {
                st.hud_status_text = "0 matches left — click Reset and try again.".to_string();
            } else {
                if cands.len() <= 5 {
                    st.hud_memory_addr = cands[0];
                    st.save_config();
                }
                st.hud_status_text = format!("Step B: {} candidates (repeat if >1).", cands.len());
            }
        }
    }

    pub fn reset_hud_scan(&self, state: &SharedState) {
        self.hud_candidates.lock().unwrap().clear();
        let mut st = state.lock().unwrap();
        st.hud_memory_addr = 0;
        st.hud_status_text = "HUD scan reset.".to_string();
        st.save_config();
    }

    pub fn toggle_fh6_hud(&self, state: &SharedState) {
        let (addr, connected, cur_vis) = {
            let st = state.lock().unwrap();
            (st.hud_memory_addr, st.fh6_connected, st.fh6_hud_visible)
        };
        let next_vis = !cur_vis;
        if addr != 0 && connected {
            let pm_guard = self.pm.lock().unwrap();
            if let Some(ref pm) = *pm_guard {
                let target = if next_vis { 1.0f32 } else { 0.0f32 };
                if pm.write_f32(addr, target) {
                    let mut st = state.lock().unwrap();
                    st.fh6_hud_visible = next_vis;
                    return;
                }
            }
        }
        state.lock().unwrap().fh6_hud_visible = next_vis;
    }

    pub fn scan_cam_step(&self, state: &SharedState, step: &str) {
        let pm_guard = self.pm.lock().unwrap();
        let Some(ref pm) = *pm_guard else {
            state.lock().unwrap().cam_ram_status_text = "Launch ForzaHorizon6.exe first!".to_string();
            return;
        };
        let mut cands = self.cam_candidates.lock().unwrap();
        if step == "init" {
            let mut found = Vec::new();
            for (base, size) in pm.scan_rw_regions() {
                if let Some(buf) = pm.read_bytes(base, size) {
                    let mut i = 0;
                    while i + 4 <= buf.len() {
                        let v = f32::from_le_bytes([buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]);
                        if v.is_finite() && (-5000.0..=5000.0).contains(&v) && v.abs() > 0.05 {
                            found.push((base + i, v));
                            if found.len() >= 150_000 {
                                break;
                            }
                        }
                        i += 4;
                    }
                }
                if found.len() >= 150_000 {
                    break;
                }
            }
            *cands = found;
            state.lock().unwrap().cam_ram_status_text =
                format!("Cam Step A: {} floats. Fly UP (RT/E) -> Step B!", cands.len());
        } else if step == "up" {
            let mut filtered = Vec::new();
            for &(addr, old_v) in cands.iter() {
                if let Some(new_v) = pm.read_f32(addr) {
                    let d = new_v - old_v;
                    if (0.5..=250.0).contains(&d) {
                        filtered.push((addr, new_v));
                    }
                }
            }
            *cands = filtered;
            let mut st = state.lock().unwrap();
            if !cands.is_empty() {
                st.cam_y_addr = cands[0].0;
                st.cam_ram_status_text =
                    format!("CAM Y LOCKED @ 0x{:X} ({} matches)", cands[0].0, cands.len());
                st.save_config();
            } else {
                st.cam_ram_status_text = "0 matches — Reset & fly higher before Step B.".to_string();
            }
        }
    }

    pub fn reset_cam_scan(&self, state: &SharedState) {
        self.cam_candidates.lock().unwrap().clear();
        let mut st = state.lock().unwrap();
        st.cam_y_addr = 0;
        st.cam_ram_status_text = "Camera RAM hook reset.".to_string();
        st.save_config();
    }

    pub fn write_cam_xyz_delta(&self, state: &SharedState, dx: f32, dy: f32, dz: f32) {
        let (addr, connected) = {
            let st = state.lock().unwrap();
            (st.cam_y_addr, st.fh6_connected)
        };
        if addr == 0 || !connected {
            return;
        }
        let pm_guard = self.pm.lock().unwrap();
        let Some(ref pm) = *pm_guard else {
            return;
        };
        if dy.abs() > 0.0001 {
            if let Some(cur_y) = pm.read_f32(addr) {
                if (-50000.0..=50000.0).contains(&cur_y) {
                    let _ = pm.write_f32(addr, cur_y + dy);
                }
            }
        }
        if dx.abs() > 0.001 || dz.abs() > 0.001 {
            if let (Some(cx), Some(cz)) = (pm.read_f32(addr - 4), pm.read_f32(addr + 4)) {
                if (-50000.0..=50000.0).contains(&cx) && (-50000.0..=50000.0).contains(&cz) {
                    let _ = pm.write_f32(addr - 4, cx + dx);
                    let _ = pm.write_f32(addr + 4, cz + dz);
                }
            }
        }
    }

    pub fn scan_cam_rot_step(&self, state: &SharedState, step: &str) {
        let pm_guard = self.pm.lock().unwrap();
        let Some(ref pm) = *pm_guard else {
            state.lock().unwrap().cam_rot_status_text = "Launch ForzaHorizon6.exe first!".to_string();
            return;
        };
        let mut cands = self.cam_rot_candidates.lock().unwrap();
        if step == "init" {
            let mut found = Vec::new();
            for (base, size) in pm.scan_rw_regions() {
                if let Some(buf) = pm.read_bytes(base, size) {
                    let mut i = 0;
                    while i + 4 <= buf.len() {
                        let v = f32::from_le_bytes([buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]);
                        if v.is_finite() && (-6.3..=6.3).contains(&v) && v.abs() > 0.001 {
                            found.push((base + i, v));
                            if found.len() >= 150_000 {
                                break;
                            }
                        }
                        i += 4;
                    }
                }
                if found.len() >= 150_000 {
                    break;
                }
            }
            *cands = found;
            state.lock().unwrap().cam_rot_status_text =
                format!("Rot Step A: {} floats. Turn camera ~45° -> Step B!", cands.len());
        } else if step == "turn" {
            let filtered: Vec<(usize, f32)> = cands
                .iter()
                .filter_map(|&(addr, old_v)| {
                    let new_v = pm.read_f32(addr)?;
                    let d = (new_v - old_v).abs();
                    if new_v.is_finite() && (-6.3..=6.3).contains(&new_v) && (0.15..=3.2).contains(&d) {
                        Some((addr, new_v))
                    } else {
                        None
                    }
                })
                .collect();
            *cands = filtered;
            let mut st = state.lock().unwrap();
            if !cands.is_empty() {
                st.cam_yaw_addr = cands[0].0;
                st.cam_rot_status_text =
                    format!("CAM ROT LOCKED @ 0x{:X} ({} matches)", cands[0].0, cands.len());
                st.save_config();
            } else {
                st.cam_rot_status_text = "0 matches — Reset & turn ~45° before Step B.".to_string();
            }
        }
    }

    pub fn reset_cam_rot_scan(&self, state: &SharedState) {
        self.cam_rot_candidates.lock().unwrap().clear();
        let mut st = state.lock().unwrap();
        st.cam_yaw_addr = 0;
        st.cam_rot_status_text = "Camera rotation RAM hook reset.".to_string();
        st.save_config();
    }

    pub fn write_cam_rot_delta(&self, state: &SharedState, dyaw_deg: f32, dpitch_deg: f32) -> bool {
        let (addr, connected) = {
            let st = state.lock().unwrap();
            (st.cam_yaw_addr, st.fh6_connected)
        };
        if addr == 0 || !connected {
            return false;
        }
        let pm_guard = self.pm.lock().unwrap();
        let Some(ref pm) = *pm_guard else {
            return false;
        };
        let dyaw_rad = dyaw_deg.to_radians();
        let dpitch_rad = dpitch_deg.to_radians();
        let Some(cur_yaw) = pm.read_f32(addr) else {
            return false;
        };
        if !cur_yaw.is_finite() || !(-12.6..=12.6).contains(&cur_yaw) {
            return false;
        }
        let ok = pm.write_f32(addr, cur_yaw + dyaw_rad);
        if dpitch_rad.abs() > 0.0001 {
            if let Some(cur_pitch) = pm.read_f32(addr + 4) {
                if cur_pitch.is_finite() && (-3.2..=3.2).contains(&cur_pitch) {
                    let next_p = (cur_pitch + dpitch_rad).clamp(-1.55, 1.55);
                    let _ = pm.write_f32(addr + 4, next_p);
                }
            }
        }
        ok
    }
}

pub fn physics_and_memory_loop(
    state: SharedState,
    input: Arc<InputController>,
    mem: Arc<MemoryBridge>,
) {
    let mut last_tick = Instant::now();
    let mut last_proc_check = Instant::now() - Duration::from_secs(5);

    loop {
        if !state.lock().unwrap().running {
            break;
        }
        let now = Instant::now();
        let dt = now.duration_since(last_tick).as_secs_f32().min(0.05);
        last_tick = now;

        if now.duration_since(last_proc_check).as_secs_f32() >= 1.5 {
            last_proc_check = now;
            let profile = state.lock().unwrap().game_profile.clone();
            if let Some(pid) = find_game_pid(&profile) {
                let need_attach = mem.pm.lock().unwrap().as_ref().map(|p| p.pid != pid).unwrap_or(true);
                if need_attach {
                    let attached = ProcessMemory::attach(pid);
                    let ok = attached.is_some();
                    *mem.pm.lock().unwrap() = attached;
                    let mut st = state.lock().unwrap();
                    st.fh6_connected = ok;
                    st.pid = if ok { Some(pid) } else { None };
                }
            } else {
                *mem.pm.lock().unwrap() = None;
                let mut st = state.lock().unwrap();
                st.fh6_connected = false;
                st.pid = None;
            }
        }

        let (hud_addr, hud_vis, track_mode, track_strafe_x, track_strength) = {
            let st = state.lock().unwrap();
            (
                st.hud_memory_addr,
                st.fh6_hud_visible,
                st.track_mode,
                st.track_strafe_x,
                st.track_strength,
            )
        };

        if hud_addr != 0 && !hud_vis {
            if let Some(ref pm) = *mem.pm.lock().unwrap() {
                let _ = pm.write_f32(hud_addr, 0.0);
            }
        }

        if track_mode && track_strafe_x.abs() > 0.08 {
            let orbit_yaw = -track_strafe_x * track_strength * dt * 28.0;
            if !mem.write_cam_rot_delta(&state, orbit_yaw, 0.0) && InputController::is_fh6_foreground(&state) {
                input.send_camera_delta(&state, orbit_yaw, 0.0, false);
            }
        }

        input.update_arrow_camera_holds();
        input.update_xbox_right_stick();

        std::thread::sleep(Duration::from_millis(8));
    }
}

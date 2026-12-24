use std::io::Write;
use std::net::{SocketAddr, TcpListener};
use std::time::Duration;
use windows::Win32::Media::Audio::{
    eConsole, eRender, IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator,
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_LOOPBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, WAVEFORMATEX,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
};

use crate::state::SharedState;

const WAVE_FORMAT_PCM: u16 = 1;

struct ComGuard;
impl Drop for ComGuard {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}

pub fn run_audio_server(state: SharedState, port: u16) {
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

        stream_wasapi_loopback(&state, &mut client);
    }
}

pub fn capture_wasapi_pcm_loop<F>(should_run: impl Fn() -> bool, mut on_pcm: F) -> bool
where
    F: FnMut(&[u8]) -> bool,
{
    unsafe {
        if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
            return false;
        }
        let _com = ComGuard;

        let Ok(enumerator): Result<IMMDeviceEnumerator, _> =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
        else {
            return false;
        };

        let Ok(device) = enumerator.GetDefaultAudioEndpoint(eRender, eConsole) else {
            return false;
        };

        let Ok(audio_client) = device.Activate::<IAudioClient>(CLSCTX_ALL, None) else {
            return false;
        };

        let wfx = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM,
            nChannels: 2,
            nSamplesPerSec: 48_000,
            nAvgBytesPerSec: 48_000 * 4,
            nBlockAlign: 4,
            wBitsPerSample: 16,
            cbSize: 0,
        };

        let flags = AUDCLNT_STREAMFLAGS_LOOPBACK
            | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
            | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;

        if audio_client
            .Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 200_000, 0, &wfx, None)
            .is_err()
        {
            return false;
        }

        let Ok(capture) = audio_client.GetService::<IAudioCaptureClient>() else {
            return false;
        };

        if audio_client.Start().is_err() {
            return false;
        }

        let mut silence_buf = vec![0u8; 480 * 4];
        while should_run() {
            let mut packet_len = match capture.GetNextPacketSize() {
                Ok(len) => len,
                Err(_) => break,
            };

            if packet_len == 0 {
                std::thread::sleep(Duration::from_millis(4));
                continue;
            }

            let mut keep_going = true;
            while packet_len > 0 {
                let mut data_ptr = std::ptr::null_mut();
                let mut num_frames = 0u32;
                let mut buf_flags = 0u32;

                if capture
                    .GetBuffer(&mut data_ptr, &mut num_frames, &mut buf_flags, None, None)
                    .is_err()
                {
                    keep_going = false;
                    break;
                }

                let byte_count = (num_frames as usize) * 4;
                if byte_count > 0 {
                    if (buf_flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)) != 0 || data_ptr.is_null() {
                        if silence_buf.len() < byte_count {
                            silence_buf.resize(byte_count, 0);
                        }
                        if !on_pcm(&silence_buf[..byte_count]) {
                            keep_going = false;
                        }
                    } else {
                        let slice = std::slice::from_raw_parts(data_ptr, byte_count);
                        if !on_pcm(slice) {
                            keep_going = false;
                        }
                    }
                }

                let _ = capture.ReleaseBuffer(num_frames);
                if !keep_going {
                    break;
                }

                packet_len = match capture.GetNextPacketSize() {
                    Ok(len) => len,
                    Err(_) => {
                        keep_going = false;
                        break;
                    }
                };
            }

            if !keep_going {
                break;
            }
        }

        let _ = audio_client.Stop();
        true
    }
}

fn stream_wasapi_loopback(state: &SharedState, client: &mut std::net::TcpStream) {
    let _ = capture_wasapi_pcm_loop(
        || state.lock().unwrap().running && state.lock().unwrap().stream_enabled,
        |pcm| client.write_all(pcm).is_ok(),
    );
}

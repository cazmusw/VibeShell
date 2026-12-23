//! Opt-in desktop-output spectrum. No microphone fallback, PCM never reaches a project.
use std::{
    io::{self, Read},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    thread,
};

const N: usize = 512;
pub(super) struct Monitor {
    process: Child,
    latest: Arc<Mutex<Option<Vec<f32>>>>,
}
impl Monitor {
    pub(super) fn start() -> io::Result<Self> {
        let pactl = option_env!("MOSAIC_PACTL")
            .ok_or_else(|| io::Error::other("Pulse monitor unavailable"))?;
        let path = std::path::Path::new(pactl).with_file_name("parec");
        let mut process = Command::new(path)
            .args([
                "--device=@DEFAULT_MONITOR@",
                "--raw",
                "--format=s16le",
                "--channels=2",
                "--rate=22050",
                "--latency-msec=45",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut samples = process
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("No monitor stream"))?;
        let latest = Arc::new(Mutex::new(None));
        let out = latest.clone();
        thread::spawn(move || {
            let mut pcm = [0u8; N * 4];
            while samples.read_exact(&mut pcm).is_ok() {
                *out.lock().unwrap_or_else(|e| e.into_inner()) = Some(spectrum(&pcm));
            }
        });
        Ok(Self { process, latest })
    }
    pub(super) fn take(&self) -> Option<Vec<f32>> {
        self.latest.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}
impl Drop for Monitor {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}
fn spectrum(pcm: &[u8; N * 4]) -> Vec<f32> {
    let mut result = vec![0.; 128];
    for ch in 0..2 {
        let mut a = [(0f32, 0f32); N];
        for i in 0..N {
            let at = i * 4 + 2 * ch;
            let x = f32::from(i16::from_le_bytes([pcm[at], pcm[at + 1]])) / 32768.;
            let idx = i.reverse_bits() >> (usize::BITS - N.ilog2());
            a[idx].0 = x * (0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / (N - 1) as f32).cos());
        }
        let mut k = 2;
        while k <= N {
            for block in (0..N).step_by(k) {
                for j in 0..k / 2 {
                    let (s, c) = (-std::f32::consts::TAU * j as f32 / k as f32).sin_cos();
                    let (x, y) = a[block + j + k / 2];
                    let t = (x * c - y * s, x * s + y * c);
                    let v = a[block + j];
                    a[block + j] = (v.0 + t.0, v.1 + t.1);
                    a[block + j + k / 2] = (v.0 - t.0, v.1 - t.1);
                }
            }
            k *= 2;
        }
        for (i, &(r, im)) in a.iter().take(N / 2).enumerate().skip(1) {
            let bucket = ((i as f32).ln() / (N as f32 / 2.).ln() * 64.).floor() as usize;
            let index = ch * 64 + bucket.min(63);
            result[index] = f32::max(result[index], (r.hypot(im) * 4. / N as f32).min(1.));
        }
    }
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stereo_fft_reports_real_left_tone_and_silent_right() {
        let mut pcm = [0u8; N * 4];
        for i in 0..N {
            let x = (20000. * (std::f32::consts::TAU * 32. * i as f32 / N as f32).sin()) as i16;
            pcm[i * 4..i * 4 + 2].copy_from_slice(&x.to_le_bytes());
        }
        let spec = spectrum(&pcm);
        let peak = spec[..64]
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .unwrap();
        assert_eq!(peak.0, 40);
        assert!(*peak.1 > 0.5);
        assert!(spec[64..].iter().all(|v| *v == 0.));
    }
}

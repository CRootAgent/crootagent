use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotifyKind {
    Complete,
    Failover,
    Error,
}

fn ensure_wav_asset(
    filename: &str,
    duration_secs: f32,
    notes: &[(f32, f32, f32)],
    harmonic_ratio: f32,
    harmonic_mix: f32,
    decay_rate: f32,
) -> Option<PathBuf> {
    let dir = crate::config::Config::config_dir();
    let path = if fs::create_dir_all(&dir).is_ok() {
        dir.join(filename)
    } else {
        std::env::temp_dir().join(filename)
    };
    if path.exists() && fs::metadata(&path).map(|m| m.len() > 1000).unwrap_or(false) {
        return Some(path);
    }

    let sample_rate: u32 = 22_050;
    let total_samples = (sample_rate as f32 * duration_secs) as usize;

    let mut pcm: Vec<i16> = Vec::with_capacity(total_samples);
    for i in 0..total_samples {
        let t = i as f32 / sample_rate as f32;
        let mut mixed = 0.0_f32;
        for &(start, freq, amp) in notes {
            if t >= start {
                let dt = t - start;
                let attack = (dt / 0.008).min(1.0);
                let decay = (-dt * decay_rate).exp();
                let env = attack * decay;
                let fundamental = (2.0 * std::f32::consts::PI * freq * dt).sin();
                let overtone =
                    harmonic_mix * (2.0 * std::f32::consts::PI * (freq * harmonic_ratio) * dt).sin();
                mixed += amp * env * (fundamental + overtone);
            }
        }
        let clamped = (mixed * 0.65).clamp(-0.98, 0.98);
        pcm.push((clamped * i16::MAX as f32) as i16);
    }

    let data_bytes = (pcm.len() * 2) as u32;
    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());
    for s in pcm {
        wav.extend_from_slice(&s.to_le_bytes());
    }

    fs::write(&path, wav).ok()?;
    Some(path)
}

/// Generate and cache Lontar's custom 3-note ascending Nusantara pentatonic bell chime (D5 -> A5 -> D6).
pub fn ensure_lontar_chime_wav() -> Option<PathBuf> {
    ensure_wav_asset(
        "lontar-chime.wav",
        0.62,
        &[
            (0.00, 587.33, 0.42),
            (0.11, 880.00, 0.36),
            (0.23, 1174.66, 0.34),
        ],
        2.0,
        0.22,
        7.8,
    )
}

/// Generate and cache Lontar's distinct 3-pulse pivot chime (E5 -> G5 -> E5) for provider failover.
pub fn ensure_lontar_failover_wav() -> Option<PathBuf> {
    ensure_wav_asset(
        "lontar-failover.wav",
        0.50,
        &[
            (0.00, 659.25, 0.38),
            (0.10, 783.99, 0.36),
            (0.21, 659.25, 0.34),
        ],
        1.5,
        0.26,
        9.5,
    )
}

/// Generate and cache Lontar's distinct 2-note descending warning alert (F4 -> C4) for errors.
pub fn ensure_lontar_error_wav() -> Option<PathBuf> {
    ensure_wav_asset(
        "lontar-error.wav",
        0.56,
        &[
            (0.00, 349.23, 0.48),
            (0.16, 261.63, 0.52),
        ],
        3.0,
        0.28,
        6.2,
    )
}

pub fn play_lontar_sound(kind: NotifyKind) -> bool {
    let wav_opt = match kind {
        NotifyKind::Complete => ensure_lontar_chime_wav(),
        NotifyKind::Failover => ensure_lontar_failover_wav(),
        NotifyKind::Error => ensure_lontar_error_wav(),
    };
    let Some(wav_path) = wav_opt else {
        return false;
    };
    #[cfg(target_os = "macos")]
    {
        return Command::new("afplay")
            .arg(&wav_path)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .is_ok();
    }
    #[cfg(target_os = "linux")]
    {
        if Command::new("paplay")
            .arg(&wav_path)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .is_ok()
        {
            return true;
        }
        return Command::new("aplay")
            .args(["-q", wav_path.to_string_lossy().as_ref()])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .is_ok();
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = wav_path;
        false
    }
}

pub fn play_lontar_custom_chime() -> bool {
    play_lontar_sound(NotifyKind::Complete)
}

pub fn send_notification(kind: NotifyKind, title: &str, body: &str) {
    if !play_lontar_sound(kind) {
        let _ = io::stdout().write_all(b"\x07");
        let _ = io::stdout().flush();
    }

    let banner_title = match kind {
        NotifyKind::Complete => "Lontar ✦",
        NotifyKind::Failover => "Lontar ↻ Failover",
        NotifyKind::Error => "Lontar ✖ Error",
    };
    let clean_subtitle = title.replace('"', "'").replace('\n', " ");
    let clean_body: String = body
        .replace('"', "'")
        .replace('\n', " ")
        .chars()
        .take(140)
        .collect();

    #[cfg(target_os = "macos")]
    {
        let script = format!(
            "display notification \"{}\" with title \"{}\" subtitle \"{}\"",
            clean_body, banner_title, clean_subtitle
        );
        let _ = Command::new("osascript")
            .args(["-e", &script])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
    #[cfg(target_os = "linux")]
    {
        let urgency = match kind {
            NotifyKind::Error => "critical",
            NotifyKind::Failover => "normal",
            NotifyKind::Complete => "normal",
        };
        let _ = Command::new("notify-send")
            .args([
                "-a",
                "Lontar",
                "-u",
                urgency,
                &format!("{} {}", banner_title, clean_subtitle),
                &clean_body,
            ])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
    #[cfg(target_os = "windows")]
    {
        let _ = (&banner_title, &clean_subtitle, &clean_body);
    }
}

pub fn send_completion_notification(title: &str, body: &str) {
    send_notification(NotifyKind::Complete, title, body);
}

pub fn send_failover_notification(title: &str, body: &str) {
    send_notification(NotifyKind::Failover, title, body);
}

pub fn send_error_notification(title: &str, body: &str) {
    send_notification(NotifyKind::Error, title, body);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_three_distinct_wav_assets() {
        let dir = tempfile::tempdir().unwrap();
        std::env::set_var("LONTAR_CONFIG_DIR", dir.path());
        let p_done = ensure_lontar_chime_wav().unwrap();
        let p_failover = ensure_lontar_failover_wav().unwrap();
        let p_error = ensure_lontar_error_wav().unwrap();
        let b_done = fs::read(&p_done).unwrap();
        let b_failover = fs::read(&p_failover).unwrap();
        let b_error = fs::read(&p_error).unwrap();
        assert!(b_done.starts_with(b"RIFF") && b_done.len() > 20_000);
        assert!(b_failover.starts_with(b"RIFF") && b_failover.len() > 15_000);
        assert!(b_error.starts_with(b"RIFF") && b_error.len() > 18_000);
        assert_ne!(b_done, b_failover);
        assert_ne!(b_done, b_error);
        assert_ne!(b_failover, b_error);
        std::env::remove_var("LONTAR_CONFIG_DIR");
    }
}

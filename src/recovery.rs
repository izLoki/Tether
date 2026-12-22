//! Restarts Tether when the graphics stack dies under it.
//!
//! A driver reset, sleep/resume or a monitor going away can lose the GPU device. The patched
//! `egui-wgpu` (`vendor/egui-wgpu`) rebuilds it in place and sessions keep running. This is the
//! fallback for when that fails: the crash hook starts a new process, which reopens the last
//! session.

use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

/// Command line flag of a relaunched process, followed by the unix time of the crash.
const FLAG: &str = "--recovered";

/// A process that dies this soon after being relaunched is not relaunched again.
const MIN_UPTIME_SECS: u64 = 60;

/// Panics caused by the display or GPU going away, matched against the panic message.
const DISPLAY_LOSS: [&str; 6] = [
    "GPU recovery failed",
    "Failed to create staging buffer",
    "Invalid monitor handle",
    "Error in Device::poll",
    "Error in Surface::",
    "The surface isn't supported by this adapter",
];

fn is_display_loss(message: &str) -> bool {
    DISPLAY_LOSS.iter().any(|m| message.contains(m))
}

/// When this process was relaunched after a crash: the time of that crash.
pub fn recovered_at(args: &[String]) -> Option<u64> {
    let flag = args.iter().position(|a| a == FLAG)?;
    args.get(flag + 1)?.parse().ok()
}

fn should_relaunch(message: &str, recovered_at: Option<u64>, now: u64) -> bool {
    is_display_loss(message) && recovered_at.is_none_or(|t| now.saturating_sub(t) >= MIN_UPTIME_SECS)
}

/// Called by the panic hook. Returns a line for the crash log when a relaunch was attempted.
pub(crate) fn relaunch_after_panic(message: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    if !should_relaunch(message, recovered_at(&args), now) {
        return None;
    }
    let spawned = std::env::current_exe().and_then(|exe| Command::new(exe).arg(FLAG).arg(now.to_string()).spawn());
    Some(match spawned {
        Ok(child) => format!("recovery: relaunched as process {}", child.id()),
        Err(e) => format!("recovery: relaunch failed: {e}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const GPU: &str = "Failed to create staging buffer for index data. Index count: 33765.";

    #[test]
    fn relaunches_after_losing_the_gpu_or_a_monitor() {
        assert!(should_relaunch(GPU, None, 1000));
        assert!(should_relaunch("called `Result::unwrap()` on an `Err` value: Invalid monitor handle.", None, 1000));
    }

    #[test]
    fn ignores_ordinary_panics() {
        assert!(!should_relaunch("byte index 1 is not a char boundary", None, 1000));
    }

    #[test]
    fn does_not_loop_when_the_new_process_dies_at_once() {
        assert!(!should_relaunch(GPU, Some(1000), 1000 + MIN_UPTIME_SECS - 1));
        assert!(should_relaunch(GPU, Some(1000), 1000 + MIN_UPTIME_SECS));
    }

    #[test]
    fn reads_the_crash_time_from_the_arguments() {
        let args = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(recovered_at(&args(&["tether", FLAG, "1700000000"])), Some(1_700_000_000));
        assert_eq!(recovered_at(&args(&["tether"])), None);
        assert_eq!(recovered_at(&args(&["tether", FLAG])), None);
    }
}

//! The player's local clock. The standard library gives UTC alone, and this crate holds no unsafe code to call the
//! system's own functions, so the system's date command gives the zone.

use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

/// The local time in seconds since 1970, or UTC with a line on the console when the system tells no zone.
pub fn local_seconds() -> u64 {
    let utc = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    let offset = zone().unwrap_or_else(|error| {
        eprintln!("the save's time is UTC: {error}");
        0
    });
    utc.saturating_add_signed(offset)
}

fn zone() -> Result<i64, String> {
    let mut command = if cfg!(windows) {
        let mut command = Command::new("powershell");
        command.args(["-NoProfile", "-Command", "Get-Date -Format zzz"]);
        command
    } else {
        let mut command = Command::new("date");
        command.arg("+%z");
        command
    };
    let output = command.output().map_err(|error| error.to_string())?;
    let text = String::from_utf8_lossy(&output.stdout);
    offset_seconds(text.trim()).ok_or_else(|| format!("no zone in {:?}", text.trim()))
}

/// The seconds of `+0530` or `+05:30` ahead of UTC.
fn offset_seconds(zone: &str) -> Option<i64> {
    let digits = zone.get(1..)?.replace(':', "");
    let hours: i64 = digits.get(..2)?.parse().ok()?;
    let minutes: i64 = digits.get(2..)?.parse().ok()?;
    let ahead = hours * 3600 + minutes * 60;
    match zone.get(..1)? {
        "+" => Some(ahead),
        "-" => Some(-ahead),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_zone_reads_in_either_shape() {
        assert_eq!(offset_seconds("+0100"), Some(3600));
        assert_eq!(offset_seconds("-03:30"), Some(-12_600));
        assert_eq!(offset_seconds("UTC"), None);
        assert_eq!(offset_seconds(""), None);
        assert!(zone().is_ok(), "{:?}", zone());
    }
}

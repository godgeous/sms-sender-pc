//! How a send attempt ended.

use chrono::{DateTime, Duration, Local, NaiveDate, NaiveTime, Utc};

use crate::model::Time;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SendResult {
    Sent,
    /// The modem cannot send right now. Not the message's fault, so no retry is used up.
    NotReady(String),
    Transient(String),
    Permanent(String),
}

/// `unclassified` is the modem's "Other" error. With no network cause code either, nothing
/// says the message is unacceptable, so it is worth another try.
pub fn classify(unclassified: bool, network_cause: i32, modem_says_transient: bool, error: String) -> SendResult {
    if modem_says_transient || (unclassified && network_cause == 0) {
        SendResult::Transient(error)
    } else {
        SendResult::Permanent(error)
    }
}

/// Reads the date (day/month/year) and 24-hour time typed for a scheduled message.
pub fn parse_schedule(date: &str, time: &str, now: DateTime<Local>) -> Result<Time, &'static str> {
    let date = NaiveDate::parse_from_str(date.trim(), "%d/%m/%Y").map_err(|_| "Enter the date as day/month/year.")?;
    let time = NaiveTime::parse_from_str(time.trim(), "%H:%M").map_err(|_| "Enter the time as 24-hour hours:minutes.")?;
    // The hour skipped when clocks go forward does not exist.
    let at = date.and_time(time).and_local_timezone(Local).earliest().ok_or("That time does not exist here.")?;
    if at <= now {
        return Err("Choose a time in the future.");
    }
    if at > now + Duration::days(366) {
        return Err("Choose a time within a year.");
    }
    Ok(at.with_timezone(&Utc))
}

/// A USSD code is digits, `*` and `#`, starting with `*` or `#` and ending with `#`.
pub fn is_plausible_ussd(code: &str) -> bool {
    let code = code.trim();
    code.len() <= 24
        && code.starts_with(['*', '#'])
        && code.ends_with('#')
        && code.chars().all(|c| c.is_ascii_digit() || c == '*' || c == '#')
}

/// Balance code, only where every network of the country shares it.
pub fn default_balance_code(country: &str) -> &'static str {
    if country == "84" { "*101#" } else { "" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedule_times() {
        let now = Local::now();
        let later = now + Duration::hours(2);
        let text = |f: &str| later.format(f).to_string();
        let at = parse_schedule(&text("%d/%m/%Y"), &text("%H:%M"), now).unwrap();
        assert!((at - now.with_timezone(&Utc)).num_minutes() >= 59);
        assert!(parse_schedule("01/01/2000", "10:00", now).is_err());
        assert!(parse_schedule("31/02/2030", "10:00", now).is_err());
        assert!(parse_schedule(&text("%d/%m/%Y"), "25:00", now).is_err());
        assert!(parse_schedule("01/01/2099", "10:00", now).is_err());
    }

    #[test]
    fn classification() {
        let e = String::new;
        assert_eq!(classify(false, 5, true, e()), SendResult::Transient(e()));
        assert_eq!(classify(true, 0, false, e()), SendResult::Transient(e()));
        assert_eq!(classify(true, 21, false, e()), SendResult::Permanent(e()));
        assert_eq!(classify(false, 0, false, e()), SendResult::Permanent(e()));
    }

    #[test]
    fn ussd_codes() {
        assert!(is_plausible_ussd("*101#") && is_plausible_ussd(" *101*1# ") && is_plausible_ussd("#123#"));
        for bad in ["", "101#", "*101", "*1a#", "hello"] {
            assert!(!is_plausible_ussd(bad), "{bad}");
        }
    }
}

//! How a send attempt ended.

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

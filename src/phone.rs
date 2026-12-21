//! Turns the many shapes of an address into one stable conversation key.
//!
//! `home` is the calling code that national-format numbers belong to. Empty means unknown,
//! and such numbers are then left as typed rather than filed under a guessed country.

use crate::{calling_codes, north_america};

const SHORT_CODE_MAX: usize = 6;

pub fn is_alphanumeric_sender(value: &str) -> bool {
    value.chars().any(char::is_alphabetic)
}

/// Digits of a plain number; empty when anything else is in there.
fn only_digits(value: &str) -> String {
    let mut out = String::new();
    for c in value.chars() {
        if c.is_ascii_digit() {
            out.push(c);
        } else if !"+ -.()\u{a0}".contains(c) {
            return String::new();
        }
    }
    out
}

/// The canonical form used for grouping and contact matching. Never shown.
pub fn to_key(raw: &str, home: &str) -> String {
    let trimmed = raw.trim();
    if is_alphanumeric_sender(trimmed) {
        return trimmed.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_uppercase).collect();
    }

    let mut digits = only_digits(trimmed);
    if digits.len() <= SHORT_CODE_MAX {
        return digits;
    }

    let mut international = trimmed.starts_with('+');
    if !international && digits.starts_with("00") {
        digits.drain(..2);
        international = true;
    }
    if international || home.is_empty() {
        return digits;
    }
    if digits.starts_with('0') {
        return format!("{home}{}", digits.trim_start_matches('0'));
    }
    if digits.starts_with(home) && digits.len() - home.len() >= SHORT_CODE_MAX {
        return digits;
    }
    if (7..=11).contains(&digits.len()) {
        return format!("{home}{digits}");
    }
    digits
}

/// A tidy form for display when there is no contact name.
pub fn to_display(raw: &str, home: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || is_alphanumeric_sender(trimmed) {
        return trimmed.to_string();
    }
    let key = to_key(trimmed, home);
    if key.is_empty() {
        return trimmed.to_string();
    }
    if key.len() > SHORT_CODE_MAX && calling_codes::from_international(&key).is_some() {
        format!("+{key}")
    } else {
        key
    }
}

/// Strips pasted punctuation and rejects anything that cannot be dialled.
pub fn normalize_recipient(to: &str) -> Result<String, String> {
    let trimmed = to.trim();
    let plus = trimmed.starts_with('+');
    let digits: String = trimmed.chars().filter(char::is_ascii_digit).collect();
    if !(3..=20).contains(&digits.len()) {
        return Err(format!(
            "'{to}' is not a valid phone number. Use digits, optionally with a leading '+' country code."
        ));
    }
    if trimmed.chars().skip(usize::from(plus)).any(|c| !c.is_ascii_digit() && !" -.()\u{a0}".contains(c)) {
        return Err(format!("'{to}' contains characters that are not valid in a phone number."));
    }
    Ok(if plus { format!("+{digits}") } else { digits })
}

/// Two-letter country of a number, for its flag. Empty when it cannot be told.
pub fn country_iso(raw: &str, home: &str) -> &'static str {
    let digits = international(raw.trim(), home);
    let Some(code) = calling_codes::from_international(&digits) else {
        return "";
    };
    match code {
        "1" => digits.get(1..4).map_or("US", north_america::iso),
        "7" => match digits.as_bytes().get(1) {
            Some(b'6' | b'7') => "KZ",
            _ => "RU",
        },
        "39" => "IT",
        "44" => "GB",
        "47" => "NO",
        "61" => "AU",
        "262" => "RE",
        "358" => "FI",
        "590" => "GP",
        "599" => "CW",
        _ => calling_codes::region_for(code).unwrap_or(""),
    }
}

fn international(text: &str, home: &str) -> String {
    if text.is_empty() || text.chars().any(|c| !c.is_ascii_digit() && !"+ -.()".contains(c)) {
        return String::new();
    }
    let digits: String = text.chars().filter(char::is_ascii_digit).collect();
    if text.starts_with('+') {
        return digits;
    }
    if let Some(rest) = digits.strip_prefix("00") {
        return rest.to_string();
    }
    if digits.len() <= SHORT_CODE_MAX || home.is_empty() {
        return String::new();
    }
    let key = to_key(text, home);
    if key.starts_with(home) { key } else { String::new() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leading_zero_expands_to_the_home_country() {
        for (home, typed, expected) in [
            ("49", "0151234567", "49151234567"),
            ("44", "07911123456", "447911123456"),
            ("81", "09012345678", "819012345678"),
            ("84", "0901234567", "84901234567"),
        ] {
            assert_eq!(to_key(typed, home), expected);
        }
    }

    #[test]
    fn every_spelling_of_one_number_shares_a_key() {
        let cases: [(&str, &[&str]); 3] = [
            ("49", &["0151234567", "+49151234567", "49 151 234567", "004915 1234567"]),
            ("84", &["0901234567", "+84901234567", "901234567", "0084901234567"]),
            ("1", &["2125551234", "+1 (212) 555-1234", "12125551234", "0012125551234"]),
        ];
        for (home, spellings) in cases {
            for s in spellings {
                assert_eq!(to_key(s, home), to_key(spellings[0], home), "{s}");
            }
        }
    }

    #[test]
    fn does_not_guess_a_country() {
        assert_eq!(to_key("0151234567", ""), "0151234567");
        assert_eq!(to_display("0151234567", ""), "0151234567");
        assert_eq!(to_display("0151234567", "49"), "+49151234567");
        assert_eq!(to_key("+49151234567", "1"), "49151234567");
    }

    #[test]
    fn sender_names_and_short_codes_survive() {
        for sender in ["MOBI_KM", "CATP_HaNoi", "BCD QUOCGIA"] {
            assert_eq!(to_display(sender, "84"), sender);
        }
        assert_eq!(to_key("mobi_km", "84"), to_key("MOBI_KM", "84"));
        assert_eq!(to_key("BCD QUOCGIA", "84"), "BCDQUOCGIA");
        for code in ["9199", "199", "191"] {
            assert_eq!(to_key(code, "84"), code);
            assert_eq!(to_display(code, "84"), code);
        }
        assert_eq!(to_key("   ", "84"), "");
    }

    #[test]
    fn recipients_are_checked() {
        assert_eq!(normalize_recipient(" +44 7700 900-123 "), Ok("+447700900123".into()));
        assert!(normalize_recipient("12").is_err());
        assert!(normalize_recipient("call 07700").is_err());
    }

    #[test]
    fn flags() {
        for (number, iso) in [
            ("+447700900123", "GB"), ("+91 98765 43210", "IN"), ("0049 151 234567", "DE"),
            ("+376123456", "AD"), ("+12125551234", "US"), ("+14165551234", "CA"),
            ("+18765551234", "JM"), ("+79161234567", "RU"), ("+77011234567", "KZ"),
            ("+91", "IN"), ("VODAFONE", ""), ("199", ""), ("+", ""), ("", ""),
        ] {
            assert_eq!(country_iso(number, "44"), iso, "{number}");
        }
        assert_eq!(country_iso("07700900123", "91"), "IN");
        assert_eq!(country_iso("07700900123", ""), "");
    }
}

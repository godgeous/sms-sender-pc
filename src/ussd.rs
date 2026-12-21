//! What a USSD reply means, and the favourites and history kept between runs.

/// The result code Windows returns with a USSD reply (`UssdResultCode`).
pub const NO_ACTION: i32 = 0;
pub const ACTION_REQUIRED: i32 = 1;
pub const TERMINATED: i32 = 2;
pub const OTHER_CLIENT: i32 = 3;
pub const NOT_SUPPORTED: i32 = 4;
pub const NETWORK_TIMEOUT: i32 = 5;

pub const HISTORY_LIMIT: usize = 20;

#[derive(Debug, PartialEq)]
pub struct Reply {
    pub text: String,
    /// The network is showing a menu and waits for an answer.
    pub expects_answer: bool,
}

pub fn interpret(code: i32, text: &str) -> Reply {
    let text = text.trim();
    let problem = match code {
        OTHER_CLIENT => Some("Another program is using USSD. Close it and try again."),
        NOT_SUPPORTED => Some("This network or modem does not support that code."),
        NETWORK_TIMEOUT => Some("The network timed out. Try again."),
        NO_ACTION | ACTION_REQUIRED | TERMINATED => None,
        _ => Some("The network returned a result this app does not recognise."),
    };
    // Some carriers explain a failure in the text, so keep it under our own wording.
    let text = match (problem, text.is_empty()) {
        (Some(problem), true) => problem.to_string(),
        (Some(problem), false) => format!("{problem}\n{text}"),
        (None, false) => text.to_string(),
        (None, true) if code == ACTION_REQUIRED => "The network is waiting for an answer but sent no text.".into(),
        (None, true) if code == TERMINATED => {
            "The network ended the session without a reply. Some carriers answer by SMS, so check your inbox.".into()
        }
        (None, true) => "The network accepted the code but sent no text. Some carriers answer by SMS, so check your inbox.".into(),
    };
    Reply { text, expects_answer: code == ACTION_REQUIRED }
}

/// Reads a reply Windows could not turn into text, using its GSM data coding scheme.
pub fn decode_payload(scheme: u8, bytes: &[u8]) -> String {
    let ucs2 = scheme == 0x11 || (scheme & 0xC0 == 0x40 && scheme & 0x0C == 0x08);
    let text = if ucs2 {
        // Scheme 0x11 starts with a two-byte language code.
        let bytes = if scheme == 0x11 { bytes.get(2..).unwrap_or_default() } else { bytes };
        let units: Vec<u16> = bytes.chunks_exact(2).map(|b| u16::from_be_bytes([b[0], b[1]])).collect();
        String::from_utf16_lossy(&units)
    } else {
        // Most modems hand over plain characters. Packed or binary data is not guessed at.
        match std::str::from_utf8(bytes) {
            Ok(s) if s.chars().all(|c| !c.is_control() || c == '\r' || c == '\n') => s.to_string(),
            _ => String::new(),
        }
    };
    text.trim_matches(['\0', ' ', '\r', '\n']).to_string()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Favourite {
    pub code: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub time: String,
    pub code: String,
    pub reply: String,
}

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\t', "\\t").replace('\r', "").replace('\n', "\\n")
}

fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        out.push(match c {
            '\\' => match chars.next() {
                Some('t') => '\t',
                Some('n') => '\n',
                Some(other) => other,
                None => break,
            },
            c => c,
        });
    }
    out
}

fn rows<const N: usize>(stored: &str) -> impl Iterator<Item = [String; N]> + '_ {
    stored.lines().filter_map(|line| {
        let parts: Vec<String> = line.split('\t').map(unescape).collect();
        parts.try_into().ok()
    })
}

pub fn read_favourites(stored: &str) -> Vec<Favourite> {
    rows::<2>(stored).map(|[code, name]| Favourite { code, name }).collect()
}

pub fn write_favourites(list: &[Favourite]) -> String {
    list.iter().map(|f| format!("{}\t{}\n", escape(&f.code), escape(&f.name))).collect()
}

/// Adds or renames; a code appears once.
pub fn add_favourite(list: &mut Vec<Favourite>, code: &str, name: &str) {
    let name = name.trim().to_string();
    match list.iter_mut().find(|f| f.code == code) {
        Some(found) => found.name = name,
        None => list.push(Favourite { code: code.to_string(), name }),
    }
}

pub fn read_history(stored: &str) -> Vec<Entry> {
    rows::<3>(stored).map(|[time, code, reply]| Entry { time, code, reply }).collect()
}

pub fn write_history(list: &[Entry]) -> String {
    list.iter().map(|e| format!("{}\t{}\t{}\n", escape(&e.time), escape(&e.code), escape(&e.reply))).collect()
}

/// Newest first, and only the last few.
pub fn remember(list: &mut Vec<Entry>, entry: Entry) {
    list.insert(0, entry);
    list.truncate(HISTORY_LIMIT);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn results_are_told_apart() {
        assert_eq!(interpret(NO_ACTION, " Balance 5 "), Reply { text: "Balance 5".into(), expects_answer: false });
        assert!(interpret(ACTION_REQUIRED, "1. Data").expects_answer);
        assert!(interpret(NETWORK_TIMEOUT, "").text.contains("timed out"));
        assert!(interpret(NOT_SUPPORTED, "").text.contains("does not support"));
        assert!(interpret(TERMINATED, "").text.contains("check your inbox"));
        assert_eq!(interpret(TERMINATED, "Bye").text, "Bye");
        assert!(interpret(OTHER_CLIENT, "x").text.ends_with("\nx"));
    }

    #[test]
    fn payloads() {
        assert_eq!(decode_payload(0x48, &[0x00, 0x48, 0x00, 0x69]), "Hi");
        assert_eq!(decode_payload(0x11, &[0x65, 0x6E, 0x00, 0x48]), "H");
        assert_eq!(decode_payload(0x0F, b"OK\0"), "");
        assert_eq!(decode_payload(0x0F, b"OK"), "OK");
        assert_eq!(decode_payload(0x44, &[0xFF, 0x01]), "");
    }

    #[test]
    fn stored_lists_round_trip() {
        let mut favourites = Vec::new();
        add_favourite(&mut favourites, "*101#", "Balance");
        add_favourite(&mut favourites, "*101#", "Main\tbalance");
        assert_eq!(favourites.len(), 1);
        assert_eq!(read_favourites(&write_favourites(&favourites)), favourites);

        let mut history = Vec::new();
        for i in 0..HISTORY_LIMIT + 3 {
            remember(&mut history, Entry { time: "t".into(), code: i.to_string(), reply: "a\\n\nb".into() });
        }
        assert_eq!(history.len(), HISTORY_LIMIT);
        assert_eq!(history[0].code, "22");
        assert_eq!(read_history(&write_history(&history)), history);
        assert!(read_history("garbage").is_empty());
    }
}

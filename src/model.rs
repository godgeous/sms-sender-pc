//! The rows the app stores and shows.

use chrono::{DateTime, Datelike, Local, SubsecRound, Utc};

pub type Time = DateTime<Utc>;

pub fn now() -> Time {
    Utc::now().trunc_subsecs(6)
}

/// Stored form: ISO 8601 in UTC with seven fraction digits.
pub fn to_text(t: Time) -> String {
    format!("{}{:07}+00:00", t.format("%Y-%m-%dT%H:%M:%S."), t.timestamp_subsec_nanos() / 100)
}

pub fn parse_time(text: &str) -> Option<Time> {
    DateTime::parse_from_rfc3339(text).ok().map(|t| t.with_timezone(&Utc))
}

/// Stored as integers; only append.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Pending = 0,
    Sending = 1,
    Sent = 2,
    Failed = 3,
    Received = 4,
}

impl Status {
    pub fn from_i64(v: i64) -> Self {
        match v {
            0 => Self::Pending,
            1 => Self::Sending,
            2 => Self::Sent,
            4 => Self::Received,
            _ => Self::Failed,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub id: i64,
    pub to: String,
    pub from: String,
    pub body: String,
    pub created_at: Time,
    pub sent_at: Option<Time>,
    pub status: Status,
    pub retry_count: i64,
    pub error: String,
    pub next_attempt_at: Option<Time>,
    pub read_at: Option<Time>,
    /// Set only for a message the user asked to have sent later.
    pub scheduled_at: Option<Time>,
}

impl Message {
    pub fn outgoing(to: &str, body: &str) -> Self {
        Self {
            id: 0,
            to: to.into(),
            from: String::new(),
            body: body.into(),
            created_at: now(),
            sent_at: None,
            status: Status::Pending,
            retry_count: 0,
            error: String::new(),
            next_attempt_at: None,
            read_at: None,
            scheduled_at: None,
        }
    }

    pub fn incoming(from: &str, to: &str, body: &str, at: Time) -> Self {
        Self {
            from: from.into(),
            created_at: at,
            status: Status::Received,
            ..Self::outgoing(to, body)
        }
    }

    pub fn is_incoming(&self) -> bool {
        !self.from.is_empty()
    }

    pub fn is_unread(&self) -> bool {
        self.is_incoming() && self.read_at.is_none()
    }

    pub fn peer(&self) -> &str {
        if self.is_incoming() { &self.from } else { &self.to }
    }

    /// Time shown in the bubble.
    pub fn time_label(&self) -> String {
        let local = self.sent_at.unwrap_or(self.created_at).with_timezone(&Local);
        if local.date_naive() == Local::now().date_naive() {
            local.format("%H:%M").to_string()
        } else {
            local.format("%d/%m/%Y %H:%M").to_string()
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Contact {
    pub id: i64,
    pub title: String,
    pub family_name: String,
    pub given_name: String,
    pub address: String,
    pub note: String,
    pub phone: String,
}

impl Contact {
    /// Title, family name, given name; the number when all are blank.
    pub fn display_name(&self, home: &str) -> String {
        let parts: Vec<&str> = [&self.title, &self.family_name, &self.given_name]
            .into_iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .collect();
        if parts.is_empty() {
            crate::phone::to_display(&self.phone, home)
        } else {
            parts.join(" ")
        }
    }
}

#[derive(Debug, Clone)]
pub struct Conversation {
    pub peer_key: String,
    /// Address as last seen, not yet formatted.
    pub address: String,
    pub preview: String,
    pub last_at: Time,
    pub count: i64,
    pub failed: i64,
    pub unread: i64,
}

impl Conversation {
    /// Today shows a clock, this year a date, older years include the year.
    pub fn time_label(&self) -> String {
        let local = self.last_at.with_timezone(&Local);
        let today = Local::now();
        let format = if local.date_naive() == today.date_naive() {
            "%H:%M"
        } else if local.year() == today.year() {
            "%d/%m"
        } else {
            "%d/%m/%Y"
        };
        local.format(format).to_string()
    }
}

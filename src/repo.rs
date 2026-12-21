//! SQLite storage for messages, contacts and settings.

use std::path::Path;
use std::time::Duration;

use rusqlite::{params, Connection, OptionalExtension, Row};

use crate::model::{now, parse_time, to_text, Contact, Conversation, Message, Status, Time};
use crate::{calling_codes, phone};

/// Explicit country chosen by the user; empty means detect.
pub const COUNTRY_SETTING: &str = "phone.countryCode";
/// Country the stored keys were computed with.
const KEY_COUNTRY_SETTING: &str = "phone.peerKeyCountryCode";

const COLUMNS: &str =
    "Id, ToNumber, FromNumber, Body, CreatedAt, SentAt, Status, RetryCount, ErrorMessage, NextAttemptAt, ReadAt, ScheduledAt";

pub type Result<T> = rusqlite::Result<T>;

pub struct Repo {
    conn: Connection,
    home: String,
}

impl Repo {
    /// `region` is the calling code of Windows' region. It interprets what is typed from now
    /// on but never re-files history, because it is often wrong about the SIM.
    pub fn open(path: &Path, region: &str) -> Result<Self> {
        if let Some(dir) = path.parent() {
            // A failure here shows up as an error from open below.
            let _ = std::fs::create_dir_all(dir);
        }
        let conn = Connection::open(path)?;
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;")?;
        let mut repo = Self { conn, home: String::new() };
        repo.migrate()?;

        let stored = repo.setting(COUNTRY_SETTING)?;
        if calling_codes::is_known(&stored) {
            repo.apply_country(&stored)?;
        } else if calling_codes::is_known(region) {
            repo.home = region.to_string();
        }
        repo.normalise_timestamps()?;
        repo.backfill_keys()?;
        Ok(repo)
    }

    /// Calling code that national-format numbers belong to; empty when unknown.
    pub fn home(&self) -> &str {
        &self.home
    }

    fn has_column(&self, table: &str, column: &str) -> Result<bool> {
        self.conn.query_row(
            "SELECT COUNT(1) > 0 FROM pragma_table_info(?1) WHERE name = ?2",
            [table, column],
            |r| r.get(0),
        )
    }

    fn migrate(&self) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS SmsMessages (
                Id INTEGER PRIMARY KEY AUTOINCREMENT,
                ToNumber TEXT NOT NULL DEFAULT '',
                FromNumber TEXT NOT NULL DEFAULT '',
                Body TEXT NOT NULL DEFAULT '',
                CreatedAt TEXT NOT NULL,
                SentAt TEXT,
                Status INTEGER NOT NULL,
                RetryCount INTEGER NOT NULL DEFAULT 0,
                ErrorMessage TEXT NOT NULL DEFAULT ''
            );
            CREATE INDEX IF NOT EXISTS IX_SmsMessages_Status_CreatedAt ON SmsMessages(Status, CreatedAt);
            CREATE TABLE IF NOT EXISTS Contacts (
                Id INTEGER PRIMARY KEY AUTOINCREMENT,
                FamilyName TEXT NOT NULL DEFAULT '',
                GivenName TEXT NOT NULL DEFAULT '',
                Note TEXT NOT NULL DEFAULT '',
                PhoneNumber TEXT NOT NULL DEFAULT '',
                PhoneKey TEXT NOT NULL,
                CreatedAt TEXT NOT NULL
            );
            CREATE UNIQUE INDEX IF NOT EXISTS UX_Contacts_PhoneKey ON Contacts(PhoneKey);
            CREATE TABLE IF NOT EXISTS Settings (Key TEXT PRIMARY KEY, Value TEXT NOT NULL);",
        )?;
        for (column, kind) in [("NextAttemptAt", "TEXT"), ("PeerKey", "TEXT NOT NULL DEFAULT ''")] {
            if !self.has_column("SmsMessages", column)? {
                tx.execute_batch(&format!("ALTER TABLE SmsMessages ADD COLUMN {column} {kind};"))?;
            }
        }
        if !self.has_column("SmsMessages", "ReadAt")? {
            // History from before unread tracking has all been seen already.
            tx.execute_batch(
                "ALTER TABLE SmsMessages ADD COLUMN ReadAt TEXT; UPDATE SmsMessages SET ReadAt = CreatedAt;",
            )?;
        }
        if !self.has_column("SmsMessages", "ScheduledAt")? {
            tx.execute_batch("ALTER TABLE SmsMessages ADD COLUMN ScheduledAt TEXT;")?;
        }
        for column in ["Title", "Address"] {
            if !self.has_column("Contacts", column)? {
                tx.execute_batch(&format!("ALTER TABLE Contacts ADD COLUMN {column} TEXT NOT NULL DEFAULT '';"))?;
            }
        }
        tx.execute_batch(
            "CREATE INDEX IF NOT EXISTS IX_SmsMessages_PeerKey_CreatedAt ON SmsMessages(PeerKey, CreatedAt);",
        )?;
        tx.commit()
    }

    /// Adopts a country known from the SIM or the user, recomputing stored keys if it changed.
    pub fn apply_country(&mut self, code: &str) -> Result<()> {
        if !calling_codes::is_known(code) {
            return Ok(());
        }
        self.home = code.to_string();
        if self.setting(KEY_COUNTRY_SETTING)? == code {
            return Ok(());
        }
        let tx = self.conn.unchecked_transaction()?;
        for (id, from, to) in self.addresses("")? {
            let peer = if from.is_empty() { &to } else { &from };
            tx.execute("UPDATE SmsMessages SET PeerKey = ?1 WHERE Id = ?2", params![phone::to_key(peer, code), id])?;
        }
        let contacts: Vec<(i64, String)> = tx
            .prepare("SELECT Id, PhoneNumber FROM Contacts")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_>>()?;
        for (id, number) in contacts {
            // OR IGNORE: two contacts may collapse to one key; the second keeps its old one.
            tx.execute("UPDATE OR IGNORE Contacts SET PhoneKey = ?1 WHERE Id = ?2", params![phone::to_key(&number, code), id])?;
        }
        tx.commit()?;
        self.set_setting(KEY_COUNTRY_SETTING, code)
    }

    fn addresses(&self, filter: &str) -> Result<Vec<(i64, String, String)>> {
        self.conn
            .prepare(&format!("SELECT Id, FromNumber, ToNumber FROM SmsMessages {filter}"))?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect()
    }

    fn backfill_keys(&self) -> Result<()> {
        let rows = self.addresses("WHERE PeerKey = ''")?;
        let tx = self.conn.unchecked_transaction()?;
        for (id, from, to) in rows {
            let peer = if from.is_empty() { &to } else { &from };
            tx.execute("UPDATE SmsMessages SET PeerKey = ?1 WHERE Id = ?2", params![phone::to_key(peer, &self.home), id])?;
        }
        tx.commit()
    }

    /// Ordering compares timestamp text, so every row has to be in UTC.
    fn normalise_timestamps(&self) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        for column in ["CreatedAt", "SentAt", "NextAttemptAt", "ScheduledAt"] {
            let rows: Vec<(i64, String)> = tx
                .prepare(&format!(
                    "SELECT Id, {column} FROM SmsMessages
                     WHERE {column} IS NOT NULL AND {column} <> '' AND {column} NOT LIKE '%+00:00'"
                ))?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_>>()?;
            for (id, text) in rows {
                if let Some(t) = parse_time(&text) {
                    tx.execute(&format!("UPDATE SmsMessages SET {column} = ?1 WHERE Id = ?2"), params![to_text(t), id])?;
                }
            }
        }
        tx.commit()
    }

    pub fn setting(&self, key: &str) -> Result<String> {
        Ok(self
            .conn
            .query_row("SELECT Value FROM Settings WHERE Key = ?1", [key], |r| r.get(0))
            .optional()?
            .unwrap_or_default())
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO Settings (Key, Value) VALUES (?1, ?2)
             ON CONFLICT(Key) DO UPDATE SET Value = excluded.Value",
            [key, value],
        )?;
        Ok(())
    }

    pub fn insert(&self, m: &Message) -> Result<i64> {
        // Our own messages are never unread.
        let read = if m.is_incoming() { m.read_at } else { m.read_at.or(Some(m.created_at)) };
        self.conn.execute(
            "INSERT INTO SmsMessages
                (ToNumber, FromNumber, Body, CreatedAt, SentAt, Status, RetryCount, ErrorMessage, NextAttemptAt, PeerKey, ReadAt, ScheduledAt)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                m.to,
                m.from,
                m.body,
                to_text(m.created_at),
                m.sent_at.map(to_text),
                m.status as i64,
                m.retry_count,
                m.error,
                m.next_attempt_at.map(to_text),
                phone::to_key(m.peer(), &self.home),
                read.map(to_text),
                m.scheduled_at.map(to_text),
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Saves the outcome of a send attempt. A row deleted meanwhile is simply not there.
    pub fn update_delivery(&self, m: &Message) -> Result<()> {
        self.conn.execute(
            "UPDATE SmsMessages SET SentAt = ?1, Status = ?2, RetryCount = ?3, ErrorMessage = ?4, NextAttemptAt = ?5,
             ScheduledAt = ?6 WHERE Id = ?7",
            params![
                m.sent_at.map(to_text),
                m.status as i64,
                m.retry_count,
                m.error,
                m.next_attempt_at.map(to_text),
                m.scheduled_at.map(to_text),
                m.id
            ],
        )?;
        Ok(())
    }

    fn query(&self, tail: &str, args: impl rusqlite::Params) -> Result<Vec<Message>> {
        self.conn
            .prepare(&format!("SELECT {COLUMNS} FROM SmsMessages {tail}"))?
            .query_map(args, read_message)?
            .collect()
    }

    pub fn by_id(&self, id: i64) -> Result<Option<Message>> {
        Ok(self.query("WHERE Id = ?1", [id])?.pop())
    }

    /// Pending messages whose backoff has elapsed.
    pub fn due(&self, limit: i64) -> Result<Vec<Message>> {
        self.query(
            "WHERE Status = 0 AND (NextAttemptAt IS NULL OR NextAttemptAt = '' OR NextAttemptAt <= ?1)
             ORDER BY CreatedAt, Id LIMIT ?2",
            params![to_text(now()), limit],
        )
    }

    /// When the soonest pending message is due; `Some(None)` means right away.
    pub fn earliest_pending(&self) -> Result<Option<Option<Time>>> {
        let earliest: Option<String> = self.conn.query_row(
            "SELECT MIN(COALESCE(NextAttemptAt, '')) FROM SmsMessages WHERE Status = 0",
            [],
            |r| r.get(0),
        )?;
        Ok(earliest.map(|t| parse_time(&t)))
    }

    /// Messages left mid-send by a crash would otherwise be stranded.
    pub fn requeue_interrupted(&self) -> Result<()> {
        self.conn.execute("UPDATE SmsMessages SET Status = 0, NextAttemptAt = NULL WHERE Status = 1", [])?;
        Ok(())
    }

    pub fn retry_failed(&self, id: i64) -> Result<bool> {
        Ok(self.conn.execute(
            "UPDATE SmsMessages SET Status = 0, RetryCount = 0, ErrorMessage = '', NextAttemptAt = NULL,
             ScheduledAt = NULL WHERE Id = ?1 AND Status = 3",
            [id],
        )? > 0)
    }

    /// Removes a scheduled message, unless it has already started to go out.
    pub fn cancel_scheduled(&self, id: i64) -> Result<bool> {
        Ok(self.conn.execute(
            "DELETE FROM SmsMessages WHERE Id = ?1 AND Status = 0 AND ScheduledAt IS NOT NULL",
            [id],
        )? > 0)
    }

    pub fn conversations(&self) -> Result<Vec<Conversation>> {
        // With one MAX() and no other aggregate over them, bare columns come from the newest row.
        self.conn
            .prepare(
                "SELECT g.PeerKey, x.FromNumber, x.ToNumber, x.Body, x.CreatedAt, g.Total, g.Failed, g.Unread
                 FROM (SELECT PeerKey, COUNT(1) AS Total,
                              SUM(Status = 3) AS Failed,
                              SUM(FromNumber <> '' AND ReadAt IS NULL) AS Unread
                       FROM SmsMessages WHERE PeerKey <> '' GROUP BY PeerKey) g
                 JOIN SmsMessages x ON x.Id = (SELECT Id FROM SmsMessages
                                               WHERE PeerKey = g.PeerKey
                                               ORDER BY CreatedAt DESC, Id DESC LIMIT 1)
                 ORDER BY x.CreatedAt DESC, x.Id DESC",
            )?
            .query_map([], |r| {
                let from: String = r.get(1)?;
                let to: String = r.get(2)?;
                let at: String = r.get(4)?;
                Ok(Conversation {
                    peer_key: r.get(0)?,
                    address: if from.is_empty() { to } else { from },
                    preview: r.get(3)?,
                    last_at: parse_time(&at).unwrap_or_default(),
                    count: r.get(5)?,
                    failed: r.get(6)?,
                    unread: r.get(7)?,
                })
            })?
            .collect()
    }

    /// The newest `limit` messages of a thread, oldest first.
    pub fn thread(&self, peer_key: &str, limit: i64) -> Result<Vec<Message>> {
        let mut rows = self.query(
            "WHERE PeerKey = ?1 ORDER BY CreatedAt DESC, Id DESC LIMIT ?2",
            params![peer_key, limit],
        )?;
        rows.reverse();
        Ok(rows)
    }

    pub fn mark_read(&self, peer_key: &str) -> Result<usize> {
        if peer_key.is_empty() {
            return Ok(0);
        }
        self.conn.execute(
            "UPDATE SmsMessages SET ReadAt = ?1 WHERE PeerKey = ?2 AND FromNumber <> '' AND ReadAt IS NULL",
            params![to_text(now()), peer_key],
        )
    }

    pub fn unread_count(&self) -> Result<i64> {
        self.conn.query_row(
            "SELECT COUNT(1) FROM SmsMessages WHERE FromNumber <> '' AND ReadAt IS NULL",
            [],
            |r| r.get(0),
        )
    }

    pub fn delete_messages(&self, ids: &[i64]) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        for id in ids {
            tx.execute("DELETE FROM SmsMessages WHERE Id = ?1", [id])?;
        }
        tx.commit()
    }

    pub fn delete_conversations(&self, peer_keys: &[String]) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        for key in peer_keys.iter().filter(|k| !k.is_empty()) {
            tx.execute("DELETE FROM SmsMessages WHERE PeerKey = ?1", [key])?;
        }
        tx.commit()
    }

    pub fn contacts(&self) -> Result<Vec<Contact>> {
        self.conn
            .prepare(
                "SELECT Id, Title, FamilyName, GivenName, Address, Note, PhoneNumber
                 FROM Contacts ORDER BY FamilyName, GivenName, PhoneNumber",
            )?
            .query_map([], |r| {
                Ok(Contact {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    family_name: r.get(2)?,
                    given_name: r.get(3)?,
                    address: r.get(4)?,
                    note: r.get(5)?,
                    phone: r.get(6)?,
                })
            })?
            .collect()
    }

    /// Inserts when `id` is 0, otherwise updates. One contact per number.
    pub fn save_contact(&self, c: &Contact) -> std::result::Result<i64, String> {
        let key = phone::to_key(&c.phone, &self.home);
        if key.is_empty() {
            return Err("A contact needs a phone number.".into());
        }
        let text = |e: rusqlite::Error| e.to_string();
        let clash: Option<i64> = self
            .conn
            .query_row("SELECT Id FROM Contacts WHERE PhoneKey = ?1 AND Id <> ?2", params![key, c.id], |r| r.get(0))
            .optional()
            .map_err(text)?;
        if clash.is_some() {
            return Err(format!("Another contact already uses the number {}.", phone::to_display(&c.phone, &self.home)));
        }
        let fields = [&c.title, &c.family_name, &c.given_name, &c.address, &c.note, &c.phone].map(|s| s.trim());
        let [title, family, given, address, note, number] = fields;
        if c.id == 0 {
            self.conn
                .execute(
                    "INSERT INTO Contacts (Title, FamilyName, GivenName, Address, Note, PhoneNumber, PhoneKey, CreatedAt)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![title, family, given, address, note, number, key, to_text(now())],
                )
                .map_err(text)?;
            Ok(self.conn.last_insert_rowid())
        } else {
            self.conn
                .execute(
                    "UPDATE Contacts SET Title = ?1, FamilyName = ?2, GivenName = ?3, Address = ?4, Note = ?5,
                     PhoneNumber = ?6, PhoneKey = ?7 WHERE Id = ?8",
                    params![title, family, given, address, note, number, key, c.id],
                )
                .map_err(text)?;
            Ok(c.id)
        }
    }

    pub fn delete_contact(&self, id: i64) -> Result<()> {
        self.conn.execute("DELETE FROM Contacts WHERE Id = ?1", [id])?;
        Ok(())
    }
}

fn read_message(r: &Row) -> Result<Message> {
    let time = |i: usize| -> Result<Option<Time>> { Ok(r.get::<_, Option<String>>(i)?.as_deref().and_then(parse_time)) };
    Ok(Message {
        id: r.get(0)?,
        to: r.get(1)?,
        from: r.get(2)?,
        body: r.get(3)?,
        created_at: time(4)?.unwrap_or_else(now),
        sent_at: time(5)?,
        status: Status::from_i64(r.get(6)?),
        retry_count: r.get(7)?,
        error: r.get(8)?,
        next_attempt_at: time(9)?,
        read_at: time(10)?,
        scheduled_at: time(11)?,
    })
}

//! What the window shows and what clicks do. Drawing is in `view`.

use std::collections::BTreeSet;
use std::sync::mpsc::Receiver;
use std::sync::Arc;

use simplesms::model::{Contact, Conversation, Message};
use simplesms::queue::{lock, Queue, SharedRepo};
use simplesms::send::{default_balance_code, is_plausible_ussd, parse_schedule};
use simplesms::ussd::{self, Entry, Favourite};
use windows::Win32::Foundation::HWND;

use super::canvas::{Canvas, Rect};
use super::fields::{Field, Fields};
use super::strings;
use super::theme::{self, Theme};
use crate::platform::modem::{Modem, ModemEvent};
use crate::platform::shell;
use crate::platform::ussd::{Command, Handle, Outcome};

const BALANCE_SETTING: &str = "carrier.balanceUssd";
const FAVOURITES_SETTING: &str = "ussd.favourites";
const HISTORY_SETTING: &str = "ussd.history";

/// The USSD conversation under way.
pub struct Conversing {
    id: u64,
    handle: Handle,
    code: String,
    /// The balance check the app starts itself after a refused message.
    auto: bool,
    /// False while a menu waits for the user's answer.
    pub waiting: bool,
}

#[derive(Default)]
pub struct Ussd {
    pub active: Option<Conversing>,
    last_id: u64,
    /// The latest reply or problem, as shown.
    pub message: String,
    pub favourites: Vec<Favourite>,
    pub history: Vec<Entry>,
}

/// Something that happened on another thread.
pub enum Event {
    Modem(ModemEvent),
    Queue,
    /// Conversation id, what happened, and whether that ends it.
    Ussd(u64, Outcome, bool),
}

#[derive(Clone, PartialEq)]
pub enum Hit {
    None,
    Backdrop,
    TogglePanel,
    ThemeMenu,
    SizeMenu,
    About,
    Website,
    ScheduleOpen,
    ScheduleIn(i64),
    ScheduleTomorrow,
    ScheduleConfirm,
    Unschedule(i64),
    OpenUssd,
    UssdSend,
    UssdAnswer,
    UssdCancel,
    UssdFavourite,
    UssdUseForBalance,
    UssdPick(usize),
    UssdForget(usize),
    UssdShow(usize),
    UssdCopy,
    UssdClearHistory,
    ShowMessages,
    ShowContacts,
    NewMessage,
    Thread(usize),
    DeleteThreads,
    Message(i64),
    Retry(i64),
    DeleteMessages,
    SaveToContacts,
    Emoji,
    EmojiPick(String),
    Send,
    PanelSizer,
    ComposerSizer,
    AddContact,
    Contact(usize),
    ContactSave,
    ContactDelete,
    ContactCancel,
    PickTheme(usize),
    PickSize(usize),
    CopyMessage(i64),
    DeleteMessage(i64),
    ConfirmYes,
    ConfirmNo,
}

/// A deletion waiting for the user to agree.
#[derive(Clone, PartialEq)]
pub enum Confirm {
    Messages(Vec<i64>),
    Threads(Vec<String>, String),
}

/// A panel drawn over the window.
#[derive(Clone, PartialEq)]
pub enum Overlay {
    None,
    Emoji,
    Ussd,
    Schedule,
    About,
    ThemeMenu,
    SizeMenu,
    /// Message id and where it was right-clicked.
    MessageMenu(i64, f32, f32),
    Confirm(Confirm),
}

#[derive(Default)]
pub struct Scroll {
    pub list: f32,
    /// Distance from the newest message.
    pub thread: f32,
    pub form: f32,
    pub emoji: f32,
    pub ussd: f32,
}

pub struct App {
    pub window: HWND,
    pub canvas: Canvas,
    pub fields: Fields,
    pub repo: SharedRepo,
    pub queue: Queue,
    pub modem: Option<Arc<Modem>>,
    pub events: Receiver<Event>,

    pub theme: Theme,
    pub theme_name: String,
    pub text_size: f32,
    pub panel_width: f32,
    pub panel_visible: bool,
    pub composer_height: f32,
    pub dpi: f32,

    pub contacts_view: bool,
    pub threads: Vec<Conversation>,
    pub contacts: Vec<Contact>,
    pub selected: Option<String>,
    pub composing_new: bool,
    pub marked_threads: BTreeSet<String>,
    pub messages: Vec<Message>,
    pub marked_messages: BTreeSet<i64>,
    pub editing: Option<i64>,
    pub contact_status: String,
    pub status: String,
    pub notice: String,
    pub ussd: Ussd,
    pub schedule_error: String,
    pub overlay: Overlay,
    pub scroll: Scroll,
    pub dragging: Option<Hit>,
    pub hits: Vec<(Rect, Hit)>,
}

impl App {
    pub fn home(&self) -> String {
        lock(&self.repo).home().to_string()
    }

    fn setting(&self, key: &str) -> String {
        lock(&self.repo).setting(key).unwrap_or_default()
    }

    pub fn save_setting(&mut self, key: &str, value: &str) {
        let result = lock(&self.repo).set_setting(key, value);
        self.report(result);
    }

    fn report<T>(&mut self, result: rusqlite::Result<T>) -> Option<T> {
        result.map_err(|e| self.status = format!("Database error: {e}")).ok()
    }

    pub fn load_preferences(&mut self) {
        let number = |text: String, fallback: f32, low: f32, high: f32| {
            text.parse::<f32>().map_or(fallback, |v| v.clamp(low, high))
        };
        self.text_size = number(self.setting("ui.fontSize"), 15.0, 11.0, 28.0);
        self.panel_width = number(self.setting("ui.leftPanelWidth"), 320.0, 180.0, 640.0);
        self.composer_height = number(self.setting("ui.composerHeight.v2"), 96.0, 90.0, 600.0);
        let name = self.setting("ui.theme");
        self.set_theme(if name.is_empty() { "Windows" } else { &name });
    }

    pub fn set_theme(&mut self, name: &str) {
        self.theme_name = name.to_string();
        self.theme = theme::get(name);
    }

    /// Reloads the lists, keeping the selection by identity.
    pub fn refresh(&mut self) {
        let loaded = {
            let repo = lock(&self.repo);
            repo.conversations().and_then(|t| Ok((t, repo.contacts()?)))
        };
        if let Some((threads, contacts)) = self.report(loaded) {
            self.threads = threads;
            self.contacts = contacts;
        }
        let exists = |key: &String| self.threads.iter().any(|t| &t.peer_key == key);
        self.marked_threads.retain(|k| exists(k));
        if self.selected.as_ref().is_some_and(|k| !exists(k)) {
            self.selected = None;
        }
        if self.selected.is_none() && !self.composing_new {
            self.selected = self.threads.first().map(|t| t.peer_key.clone());
        }
        self.load_messages();
    }

    fn load_messages(&mut self) {
        let loaded = match &self.selected {
            Some(key) => lock(&self.repo).thread(key, 500),
            None => Ok(Vec::new()),
        };
        if let Some(messages) = self.report(loaded) {
            self.marked_messages.retain(|id| messages.iter().any(|m| m.id == *id));
            self.messages = messages;
        }
    }

    pub fn current(&self) -> Option<&Conversation> {
        let key = self.selected.as_ref()?;
        self.threads.iter().find(|t| &t.peer_key == key)
    }

    pub fn contact_for(&self, key: &str, home: &str) -> Option<&Contact> {
        self.contacts.iter().find(|c| simplesms::phone::to_key(&c.phone, home) == key)
    }

    pub fn title_of(&self, thread: &Conversation, home: &str) -> String {
        match self.contact_for(&thread.peer_key, home) {
            Some(c) => c.display_name(home),
            None => simplesms::phone::to_display(&thread.address, home),
        }
    }

    /// Threads matching the search box, as indices into `threads`.
    pub fn visible_threads(&self, home: &str) -> Vec<usize> {
        let query = self.fields.text(Field::Search).trim().to_lowercase();
        (0..self.threads.len())
            .filter(|&i| {
                let t = &self.threads[i];
                query.is_empty()
                    || self.title_of(t, home).to_lowercase().contains(&query)
                    || simplesms::phone::to_display(&t.address, home).contains(&query)
                    || t.address.contains(&query)
            })
            .collect()
    }

    fn open_thread(&mut self, key: String) {
        if self.selected.as_ref() != Some(&key) {
            self.fields.set_text(Field::Composer, "");
            self.marked_messages.clear();
            self.scroll.thread = 0.0;
        }
        self.selected = Some(key);
        self.composing_new = false;
        self.load_messages();
        // Restarts the dwell before the thread counts as read.
        super::window::arm_read_timer(self.window);
    }

    /// Arriving is not reading: only a thread actually on screen is marked.
    pub fn mark_read(&mut self) {
        if self.contacts_view || !super::window::is_on_screen(self.window) {
            return;
        }
        let Some(key) = self.selected.clone() else { return };
        let marked = lock(&self.repo).mark_read(&key);
        if self.report(marked).is_some_and(|n| n > 0) {
            self.refresh();
        }
    }

    /// Now, or at the given time.
    fn send(&mut self, at: Option<simplesms::model::Time>) {
        let body = self.fields.text(Field::Composer);
        let to = if self.composing_new {
            self.fields.text(Field::Recipient)
        } else {
            self.current().map(|t| t.address.clone()).unwrap_or_default()
        };
        if body.trim().is_empty() {
            return;
        }
        if to.trim().is_empty() {
            self.status = "No recipient number.".into();
            return;
        }
        // Sender names such as VODAFONE cannot be replied to.
        let number = match simplesms::phone::normalize_recipient(&to) {
            Ok(n) => n,
            Err(e) => {
                self.status = format!("Send failed: {e}");
                return;
            }
        };
        let queued = match at {
            Some(at) => self.queue.enqueue_at(&number, &body, at),
            None => self.queue.enqueue(&number, &body),
        };
        let Some(id) = self.report(queued) else { return };
        let segments = simplesms::segments::measure(&body).segments;
        self.status = match at {
            Some(at) => format!(
                "Message #{id} to {number} is scheduled for {}",
                at.with_timezone(&chrono::Local).format("%d/%m/%Y %H:%M")
            ),
            None => format!("Queued message #{id} to {number} ({segments} segment(s))"),
        };
        self.fields.set_text(Field::Composer, "");
        self.fields.set_text(Field::Recipient, "");
        self.composing_new = false;
        self.selected = Some(simplesms::phone::to_key(&number, &self.home()));
        self.scroll.thread = 0.0;
        self.refresh();
    }

    fn fill_schedule(&mut self, at: chrono::DateTime<chrono::Local>) {
        self.fields.set_text(Field::ScheduleDate, &at.format("%d/%m/%Y").to_string());
        self.fields.set_text(Field::ScheduleTime, &at.format("%H:%M").to_string());
        self.schedule_error.clear();
    }

    fn confirm_schedule(&mut self) {
        if self.overlay != Overlay::Schedule {
            return;
        }
        if self.fields.text(Field::Composer).trim().is_empty() {
            self.schedule_error = "Type a message first.".into();
            return;
        }
        let date = self.fields.text(Field::ScheduleDate);
        let time = self.fields.text(Field::ScheduleTime);
        match parse_schedule(&date, &time, chrono::Local::now()) {
            Ok(at) => {
                self.overlay = Overlay::None;
                self.send(Some(at));
            }
            Err(e) => self.schedule_error = e.into(),
        }
    }

    /// Cancels a scheduled message and gives its text back for editing.
    fn unschedule(&mut self, id: i64) {
        let body = self.messages.iter().find(|m| m.id == id).map(|m| m.body.clone());
        let cancelled = lock(&self.repo).cancel_scheduled(id);
        if self.report(cancelled) == Some(true) {
            self.status = "Scheduled message cancelled.".into();
            if let Some(body) = body.filter(|_| self.fields.text(Field::Composer).trim().is_empty()) {
                self.fields.set_text(Field::Composer, &body);
            }
        } else {
            self.status = "Too late to cancel: the message is already on its way.".into();
        }
        self.refresh();
    }

    fn edit_contact(&mut self, contact: Contact) {
        self.editing = Some(contact.id);
        self.contact_status.clear();
        self.scroll.form = 0.0;
        for (field, value) in [
            (Field::Title, &contact.title),
            (Field::Family, &contact.family_name),
            (Field::Given, &contact.given_name),
            (Field::Phone, &contact.phone),
            (Field::Address, &contact.address),
            (Field::Note, &contact.note),
        ] {
            self.fields.set_text(field, value);
        }
    }

    fn save_contact(&mut self) {
        let Some(id) = self.editing else { return };
        let contact = Contact {
            id,
            title: self.fields.text(Field::Title),
            family_name: self.fields.text(Field::Family),
            given_name: self.fields.text(Field::Given),
            phone: self.fields.text(Field::Phone),
            address: self.fields.text(Field::Address),
            note: self.fields.text(Field::Note),
        };
        let saved = lock(&self.repo).save_contact(&contact);
        match saved {
            Ok(new_id) => {
                self.editing = Some(new_id);
                self.contact_status = format!("Saved {}", contact.display_name(&self.home()));
                self.refresh();
            }
            Err(e) => self.contact_status = format!("Save failed: {e}"),
        }
    }

    pub fn balance_code(&self) -> String {
        let stored = self.setting(BALANCE_SETTING);
        if is_plausible_ussd(&stored) {
            stored
        } else {
            default_balance_code(&self.home()).to_string()
        }
    }

    /// The typed code, if it is one.
    fn typed_code(&mut self) -> Option<String> {
        let code = self.fields.text(Field::Ussd).trim().to_string();
        if is_plausible_ussd(&code) {
            return Some(code);
        }
        self.ussd.message = "Enter a code made of digits, * and #, ending in #, for example *101#.".into();
        None
    }

    /// One conversation at a time: the radio cannot hold two.
    fn start_ussd(&mut self, code: String, auto: bool) {
        if self.ussd.active.is_some() {
            return;
        }
        self.ussd.last_id += 1;
        let id = self.ussd.last_id;
        let Some(handle) = super::window::start_ussd(id, code.clone(), self.modem.is_none()) else { return };
        self.ussd.active = Some(Conversing { id, handle, code, auto, waiting: true });
        self.ussd.message.clear();
        self.scroll.ussd = 0.0;
    }

    fn answer_ussd(&mut self) {
        let answer = self.fields.text(Field::UssdAnswer).trim().to_string();
        let Some(active) = self.ussd.active.as_mut().filter(|a| !a.waiting) else { return };
        if answer.is_empty() {
            return;
        }
        active.waiting = true;
        active.handle.send(Command::Answer(answer));
        self.fields.set_text(Field::UssdAnswer, "");
        self.ussd.message.clear();
    }

    fn cancel_ussd(&mut self) {
        if let Some(active) = self.ussd.active.take() {
            active.handle.send(Command::Cancel);
            self.ussd.message = "Cancelled.".into();
        }
    }

    fn open_ussd(&mut self) {
        self.ussd.favourites = ussd::read_favourites(&self.setting(FAVOURITES_SETTING));
        self.ussd.history = ussd::read_history(&self.setting(HISTORY_SETTING));
        // Reopening during a conversation shows it as it was.
        if let Some(active) = &self.ussd.active {
            self.fields.set_text(Field::Ussd, &active.code);
        } else {
            let code = self.balance_code();
            self.fields.set_text(Field::Ussd, &code);
            self.fields.set_text(Field::UssdName, "");
            self.ussd.message.clear();
        }
        self.scroll.ussd = 0.0;
        self.overlay = Overlay::Ussd;
    }

    fn save_favourites(&mut self) {
        let text = ussd::write_favourites(&self.ussd.favourites);
        self.save_setting(FAVOURITES_SETTING, &text);
    }

    fn ussd_event(&mut self, id: u64, outcome: Outcome, done: bool) {
        // Late news from a cancelled conversation is dropped.
        let Some(active) = self.ussd.active.as_mut().filter(|a| a.id == id) else { return };
        let (code, auto) = (active.code.clone(), active.auto);
        active.waiting = false;
        if done {
            self.ussd.active = None;
        }
        let text = match outcome {
            Outcome::Reply(reply) => reply.text,
            Outcome::Failed(e) => format!("The code failed: {e}"),
            Outcome::Expired => format!("{}\n\nThe menu closed because it was not answered.", self.ussd.message),
        };
        // Answers typed into menus may be PINs, so only replies are kept.
        let mut history = ussd::read_history(&self.setting(HISTORY_SETTING));
        let time = chrono::Local::now().format("%d %b %H:%M").to_string();
        ussd::remember(&mut history, Entry { time, code, reply: text.clone() });
        self.save_setting(HISTORY_SETTING, &ussd::write_history(&history));
        self.ussd.history = history;

        if auto && !self.notice.is_empty() {
            self.notice = format!("{}\n{text}", strings::REFUSED_HINT);
        }
        // A menu from the automatic check has nobody to answer it until the panel is opened.
        let menu_open = !done;
        self.ussd.message = text;
        self.scroll.ussd = 0.0;
        if menu_open && self.overlay == Overlay::Ussd {
            super::window::focus_later(self.window, Field::UssdAnswer);
        }
    }

    pub fn handle_events(&mut self) {
        let events: Vec<Event> = self.events.try_iter().collect();
        for event in events {
            match event {
                Event::Modem(ModemEvent::Incoming(m)) => {
                    let home = self.home();
                    let key = simplesms::phone::to_key(&m.from, &home);
                    let name = self
                        .contact_for(&key, &home)
                        .map_or_else(|| simplesms::phone::to_display(&m.from, &home), |c| c.display_name(&home));
                    if let Err(e) = shell::notify(&name, &m.body) {
                        self.status = format!("Notification failed: {}", e.message());
                    }
                    self.refresh();
                    super::window::arm_read_timer(self.window);
                }
                Event::Modem(ModemEvent::Refused) => {
                    self.notice = strings::REFUSED_HINT.into();
                    let code = self.balance_code();
                    if !code.is_empty() {
                        self.start_ussd(code, true);
                    }
                }
                Event::Modem(ModemEvent::Changed) => {}
                Event::Queue => self.refresh(),
                Event::Ussd(id, outcome, done) => self.ussd_event(id, outcome, done),
            }
        }
    }

    pub fn click(&mut self, hit: Hit, control: bool, shift: bool) {
        let inside = matches!(
            hit,
            Hit::None
                | Hit::EmojiPick(_)
                | Hit::ScheduleIn(_)
                | Hit::ScheduleTomorrow
                | Hit::ScheduleConfirm
                | Hit::Website
                | Hit::UssdSend
                | Hit::UssdAnswer
                | Hit::UssdCancel
                | Hit::UssdFavourite
                | Hit::UssdUseForBalance
                | Hit::UssdPick(_)
                | Hit::UssdForget(_)
                | Hit::UssdShow(_)
                | Hit::UssdCopy
                | Hit::UssdClearHistory
                | Hit::PickTheme(_)
                | Hit::PickSize(_)
                | Hit::CopyMessage(_)
                | Hit::DeleteMessage(_)
                | Hit::ConfirmYes
        );
        if self.overlay != Overlay::None && !inside {
            // Any click outside a panel closes it, which also cancels a deletion.
            self.overlay = Overlay::None;
            return;
        }
        match hit {
            Hit::None | Hit::Backdrop => {}
            Hit::TogglePanel => self.panel_visible = !self.panel_visible,
            Hit::ThemeMenu => self.overlay = Overlay::ThemeMenu,
            Hit::SizeMenu => self.overlay = Overlay::SizeMenu,
            Hit::PickTheme(i) => {
                self.overlay = Overlay::None;
                self.set_theme(theme::NAMES[i]);
                self.save_setting("ui.theme", theme::NAMES[i]);
                super::window::restyle(self);
            }
            Hit::PickSize(i) => {
                self.overlay = Overlay::None;
                self.text_size = strings::TEXT_SIZES[i].1;
                let value = self.text_size.to_string();
                self.save_setting("ui.fontSize", &value);
                super::window::restyle(self);
            }
            Hit::CopyMessage(id) => {
                self.overlay = Overlay::None;
                if let Some(m) = self.messages.iter().find(|m| m.id == id) {
                    super::window::copy_to_clipboard(self.window, &m.body);
                }
            }
            Hit::DeleteMessage(id) => self.overlay = Overlay::Confirm(Confirm::Messages(vec![id])),
            Hit::ConfirmNo => {}
            Hit::ConfirmYes => match std::mem::replace(&mut self.overlay, Overlay::None) {
                Overlay::Confirm(Confirm::Messages(ids)) => self.delete_messages(&ids),
                Overlay::Confirm(Confirm::Threads(keys, _)) => self.delete_threads(&keys),
                _ => {}
            },
            Hit::About => self.overlay = Overlay::About,
            Hit::Website => {
                self.overlay = Overlay::None;
                super::window::open_website(self.window);
            }
            Hit::ScheduleOpen => {
                self.fill_schedule(chrono::Local::now() + chrono::Duration::hours(1));
                self.overlay = Overlay::Schedule;
            }
            Hit::ScheduleIn(hours) => self.fill_schedule(chrono::Local::now() + chrono::Duration::hours(hours)),
            Hit::ScheduleTomorrow => {
                self.fill_schedule(chrono::Local::now() + chrono::Duration::days(1));
                self.fields.set_text(Field::ScheduleTime, "09:00");
            }
            Hit::ScheduleConfirm => self.confirm_schedule(),
            Hit::Unschedule(id) => self.unschedule(id),
            Hit::OpenUssd => self.open_ussd(),
            Hit::UssdSend => {
                if let Some(code) = self.typed_code() {
                    self.start_ussd(code, false);
                }
            }
            Hit::UssdAnswer => self.answer_ussd(),
            Hit::UssdCancel => self.cancel_ussd(),
            Hit::UssdFavourite => {
                if let Some(code) = self.typed_code() {
                    let name = self.fields.text(Field::UssdName);
                    ussd::add_favourite(&mut self.ussd.favourites, &code, &name);
                    self.save_favourites();
                    self.fields.set_text(Field::UssdName, "");
                }
            }
            Hit::UssdUseForBalance => {
                if let Some(code) = self.typed_code() {
                    self.save_setting(BALANCE_SETTING, &code);
                }
            }
            // Fills the box only: a code that buys something must not run on one click.
            Hit::UssdPick(i) => {
                if let Some(f) = self.ussd.favourites.get(i) {
                    self.fields.set_text(Field::Ussd, &f.code);
                    self.fields.set_text(Field::UssdName, &f.name);
                }
            }
            Hit::UssdForget(i) => {
                if i < self.ussd.favourites.len() {
                    self.ussd.favourites.remove(i);
                    self.save_favourites();
                }
            }
            Hit::UssdShow(i) => {
                if let Some(e) = self.ussd.history.get(i) {
                    // Not while a menu is waiting, which the old reply would hide.
                    if self.ussd.active.is_none() {
                        self.ussd.message = e.reply.clone();
                        self.fields.set_text(Field::Ussd, &e.code);
                        self.scroll.ussd = 0.0;
                    }
                }
            }
            Hit::UssdCopy => super::window::copy_to_clipboard(self.window, &self.ussd.message),
            Hit::UssdClearHistory => {
                self.ussd.history.clear();
                self.save_setting(HISTORY_SETTING, "");
            }
            Hit::ShowMessages => {
                self.contacts_view = false;
                self.refresh();
            }
            Hit::ShowContacts => {
                self.contacts_view = true;
                self.scroll.list = 0.0;
            }
            Hit::NewMessage => {
                self.composing_new = true;
                self.selected = None;
                self.messages.clear();
                self.marked_messages.clear();
                self.fields.set_text(Field::Recipient, "");
                self.fields.set_text(Field::Composer, "");
                super::window::focus_later(self.window, Field::Recipient);
            }
            Hit::Thread(index) => {
                let Some(key) = self.threads.get(index).map(|t| t.peer_key.clone()) else { return };
                if control {
                    if !self.marked_threads.remove(&key) {
                        self.marked_threads.insert(key);
                    }
                } else if shift {
                    let home = self.home();
                    let visible = self.visible_threads(&home);
                    let anchor = self.selected.as_ref().and_then(|k| {
                        visible.iter().position(|&i| &self.threads[i].peer_key == k)
                    });
                    if let (Some(a), Some(b)) = (anchor, visible.iter().position(|&i| i == index)) {
                        for &i in &visible[a.min(b)..=a.max(b)] {
                            self.marked_threads.insert(self.threads[i].peer_key.clone());
                        }
                    }
                } else {
                    self.marked_threads.clear();
                    self.open_thread(key);
                }
            }
            Hit::DeleteThreads => {
                let home = self.home();
                let names: Vec<String> = self
                    .threads
                    .iter()
                    .filter(|t| self.marked_threads.contains(&t.peer_key))
                    .map(|t| self.title_of(t, &home))
                    .collect();
                let mut preview = names.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
                if names.len() > 3 {
                    preview += &format!(" and {} more conversation(s)", names.len() - 3);
                }
                let keys = self.marked_threads.iter().cloned().collect();
                self.overlay = Overlay::Confirm(Confirm::Threads(keys, preview));
            }
            Hit::Message(id) => {
                if !control {
                    self.marked_messages.clear();
                }
                if !self.marked_messages.remove(&id) {
                    self.marked_messages.insert(id);
                }
            }
            Hit::Retry(id) => {
                let retried = self.queue.retry_failed(id);
                if let Some(ok) = self.report(retried) {
                    self.status = if ok {
                        format!("Retry queued for message #{id}")
                    } else {
                        format!("Message #{id} is not in a failed state.")
                    };
                }
                self.refresh();
            }
            Hit::DeleteMessages => {
                self.overlay = Overlay::Confirm(Confirm::Messages(self.marked_messages.iter().copied().collect()));
            }
            Hit::SaveToContacts => {
                if let Some(thread) = self.current() {
                    let home = self.home();
                    let contact = self.contact_for(&thread.peer_key, &home).cloned().unwrap_or_else(|| Contact {
                        phone: simplesms::phone::to_display(&thread.address, &home),
                        ..Contact::default()
                    });
                    self.contacts_view = true;
                    self.edit_contact(contact);
                }
            }
            Hit::Emoji => {
                self.overlay = Overlay::Emoji;
                self.scroll.emoji = 0.0;
            }
            Hit::EmojiPick(emoji) => self.fields.insert(Field::Composer, &emoji),
            Hit::Send => self.send(None),
            Hit::PanelSizer | Hit::ComposerSizer => self.dragging = Some(hit),
            Hit::AddContact => {
                self.edit_contact(Contact::default());
                super::window::focus_later(self.window, Field::Title);
            }
            Hit::Contact(index) => {
                if let Some(c) = self.contacts.get(index).cloned() {
                    self.edit_contact(c);
                }
            }
            Hit::ContactSave => self.save_contact(),
            Hit::ContactDelete => {
                if let Some(id) = self.editing.filter(|id| *id != 0) {
                    let deleted = lock(&self.repo).delete_contact(id);
                    if self.report(deleted).is_some() {
                        self.editing = None;
                        self.status = "Contact deleted.".into();
                        self.refresh();
                    }
                } else {
                    self.editing = None;
                }
            }
            Hit::ContactCancel => self.editing = None,
        }
    }

    pub fn delete_messages(&mut self, ids: &[i64]) {
        let deleted = lock(&self.repo).delete_messages(ids);
        if self.report(deleted).is_some() {
            self.status = format!("Deleted {} message(s).", ids.len());
        }
        self.marked_messages.clear();
        self.refresh();
    }

    pub fn delete_threads(&mut self, keys: &[String]) {
        let deleted = lock(&self.repo).delete_conversations(keys);
        if self.report(deleted).is_some() {
            self.status = format!("Deleted {} conversation(s).", keys.len());
        }
        self.marked_threads.clear();
        self.refresh();
    }

    pub fn drag_to(&mut self, x: f32, y: f32, height: f32) {
        match self.dragging {
            Some(Hit::PanelSizer) => self.panel_width = (x - 17.0).clamp(180.0, 640.0),
            Some(Hit::ComposerSizer) => {
                let bottom = height - 78.0;
                self.composer_height = (bottom - y).clamp(90.0, 600.0);
            }
            _ => {}
        }
    }

    pub fn end_drag(&mut self) {
        match self.dragging.take() {
            Some(Hit::PanelSizer) => {
                let value = self.panel_width.round().to_string();
                self.save_setting("ui.leftPanelWidth", &value);
            }
            Some(Hit::ComposerSizer) => {
                let value = self.composer_height.round().to_string();
                self.save_setting("ui.composerHeight.v2", &value);
            }
            _ => {}
        }
    }
}

//! Lays out and draws one frame, recording what can be clicked.

use simplesms::model::{Message, Status};
use windows::core::PCWSTR;
use windows::Win32::Globalization::{GetGeoInfoEx, GEO_FRIENDLYNAME};

use super::app::{App, Confirm, Hit, Overlay};
use super::canvas::{Align, Font, Rect};
use super::fields::{Field, CONTACT_FIELDS};
use super::strings;
use super::theme::{self, mix};

const GAP: f32 = 8.0;

fn country_name(iso: &str) -> String {
    let code: Vec<u16> = iso.encode_utf16().chain([0]).collect();
    let mut name = [0u16; 128];
    let length = unsafe { GetGeoInfoEx(PCWSTR(code.as_ptr()), GEO_FRIENDLYNAME, Some(&mut name)) };
    if length > 1 {
        String::from_utf16_lossy(&name[..length as usize - 1])
    } else {
        iso.to_string()
    }
}

fn initials(name: &str) -> String {
    name.split_whitespace()
        .filter_map(|w| w.chars().find(|c| c.is_alphabetic()))
        .take(2)
        .flat_map(char::to_uppercase)
        .collect()
}

/// Waiting for a time the user chose.
fn is_scheduled(m: &Message) -> bool {
    m.status == Status::Pending && m.scheduled_at.is_some()
}

struct Frame {
    fields: Vec<(Field, Rect)>,
}

impl App {
    fn font(&self) -> Font {
        Font { size: self.text_size, bold: false }
    }
    fn small(&self) -> Font {
        Font { size: (self.text_size - 2.0).max(11.0), bold: false }
    }
    fn line_height(&self) -> f32 {
        (self.text_size * 1.45).ceil()
    }

    fn hit(&mut self, r: Rect, hit: Hit) {
        self.hits.push((r, hit));
    }

    fn button_width(&self, label: &str) -> f32 {
        self.canvas.measure(label, self.font(), 2000.0).0 + 24.0
    }

    fn button(&mut self, r: Rect, label: &str, hit: Hit, filled: bool, primary: bool) {
        let t = self.theme;
        if primary {
            self.canvas.fill(r, t.accent, 6.0);
        } else if filled {
            self.canvas.fill(r, mix(t.card, t.text, 6), 6.0);
            self.canvas.stroke(r, t.stroke, 6.0);
        }
        let colour = if primary { 0xFFFFFF } else { t.text };
        self.canvas.line(label, r, self.font(), colour, Align::Center);
        self.hit(r, hit);
    }

    fn card(&self, r: Rect) {
        self.canvas.fill(r, self.theme.card, 8.0);
        self.canvas.stroke(r, self.theme.stroke, 8.0);
    }

    /// Draws the box of a text field and says where its edit control goes.
    fn field(&self, frame: &mut Frame, field: Field, r: Rect) {
        self.canvas.fill(r, self.theme.field, 6.0);
        self.canvas.stroke(r, self.theme.stroke, 6.0);
        let multiline = matches!(field, Field::Composer | Field::Address | Field::Note);
        let inner = if multiline {
            Rect::new(r.x + 8.0, r.y + 6.0, r.w - 12.0, r.h - 12.0)
        } else {
            let h = self.line_height().min(r.h - 4.0);
            Rect::new(r.x + 8.0, r.y + (r.h - h) / 2.0, r.w - 16.0, h)
        };
        frame.fields.push((field, inner));
    }

    fn avatar(&self, r: Rect, name: &str, iso: &str, has_contact: bool) {
        let letters = initials(name);
        let circle = Rect::new(r.x, r.y, 36.0, 36.0);
        // With no saved name the flag is the picture; with one it sits on the corner.
        if !has_contact && !iso.is_empty() {
            self.canvas.flag(iso, Rect::new(r.x, r.y + 6.0, 36.0, 24.0));
            return;
        }
        self.canvas.fill(circle, mix(self.theme.card, self.theme.accent, 55), 18.0);
        let letters = if letters.is_empty() { "#".into() } else { letters };
        let text = if self.theme.dark { 0xFFFFFF } else { 0x1A1A1A };
        self.canvas.line(&letters, circle, Font { size: 13.0, bold: true }, text, Align::Center);
        if has_contact && !iso.is_empty() {
            self.canvas.flag(iso, Rect::new(r.x + 24.0, r.y + 26.0, 18.0, 12.0));
        }
    }

    fn scrollbar(&self, view: Rect, content: f32, offset: f32) {
        if content > view.h {
            let h = (view.h * view.h / content).max(24.0);
            let y = view.y + (view.h - h) * (offset / (content - view.h));
            self.canvas.fill(Rect::new(view.right() - 4.0, y, 3.0, h), mix(self.theme.card, self.theme.text, 30), 1.5);
        }
    }

    pub fn render(&mut self, width: f32, height: f32) {
        let mut frame = Frame { fields: Vec::new() };
        self.hits.clear();
        let top = self.header(width);

        let body = Rect::new(12.0, top, width - 24.0, height - top - 12.0);
        let left_width = self.panel_width.min(body.w * 0.6);
        let (left, right) = if self.panel_visible {
            let sizer = Rect::new(body.x + left_width, body.y, 10.0, body.h);
            self.hit(sizer, Hit::PanelSizer);
            (
                Some(Rect::new(body.x, body.y, left_width, body.h)),
                Rect::new(sizer.right(), body.y, body.right() - sizer.right(), body.h),
            )
        } else {
            (None, body)
        };

        if self.contacts_view {
            if let Some(left) = left {
                self.contact_list(left);
            }
            self.contact_form(&mut frame, right);
        } else {
            if let Some(left) = left {
                self.thread_list(&mut frame, left);
            }
            self.thread(&mut frame, right);
        }

        let overlay = match self.overlay.clone() {
            Overlay::None => None,
            Overlay::Emoji => Some(self.emoji_panel(right)),
            Overlay::ThemeMenu => {
                let items = theme::NAMES
                    .iter()
                    .enumerate()
                    .map(|(i, n)| (n.to_string(), *n == self.theme_name, Hit::PickTheme(i)))
                    .collect();
                Some(self.menu_below(Hit::ThemeMenu, items, width, height))
            }
            Overlay::SizeMenu => {
                let items = strings::TEXT_SIZES
                    .iter()
                    .enumerate()
                    .map(|(i, (n, s))| (n.to_string(), *s == self.text_size, Hit::PickSize(i)))
                    .collect();
                Some(self.menu_below(Hit::SizeMenu, items, width, height))
            }
            Overlay::MessageMenu(id, x, y) => {
                let items = vec![
                    ("Copy text".to_string(), false, Hit::CopyMessage(id)),
                    ("Delete".to_string(), false, Hit::DeleteMessage(id)),
                ];
                Some(self.menu(x, y, items, width, height))
            }
            Overlay::Confirm(what) => Some(self.confirm_panel(&what, width, height)),
            Overlay::Schedule => Some(self.schedule_panel(&mut frame, right)),
            Overlay::About => Some(self.about_panel(width, height)),
            Overlay::Ussd => {
                self.ussd_panel(&mut frame, width, height);
                None
            }
        };
        // The schedule panel has fields of its own, which must survive this.
        if let Some(r) = overlay.filter(|_| self.overlay != Overlay::Schedule) {
            frame.fields.retain(|(_, f)| f.clip(r).w == 0.0 || f.clip(r).h == 0.0);
        }
        let scale = self.dpi / 96.0;
        self.fields.place(&frame.fields, scale);
    }

    fn menu_below(&mut self, button: Hit, items: Vec<(String, bool, Hit)>, width: f32, height: f32) -> Rect {
        let at = self.hits.iter().find(|(_, h)| *h == button).map_or_else(Rect::default, |(r, _)| *r);
        self.menu(at.x, at.bottom() + 4.0, items, width, height)
    }

    /// A themed menu, kept inside the window.
    fn menu(&mut self, x: f32, y: f32, items: Vec<(String, bool, Hit)>, width: f32, height: f32) -> Rect {
        let t = self.theme;
        let row = self.line_height() + 10.0;
        let widest = items.iter().map(|i| self.canvas.measure(&i.0, self.font(), 2000.0).0).fold(0.0, f32::max);
        let (w, h) = ((widest + 56.0).max(150.0), row * items.len() as f32 + 8.0);
        let panel = Rect::new(x.min(width - w - 8.0), y.min(height - h - 8.0), w, h);
        self.canvas.fill(panel, t.card, 8.0);
        self.canvas.stroke(panel, mix(t.stroke, t.text, 20), 8.0);
        self.hit(panel, Hit::None);
        for (i, (label, checked, hit)) in items.into_iter().enumerate() {
            let r = Rect::new(panel.x + 4.0, panel.y + 4.0 + i as f32 * row, w - 8.0, row);
            if checked {
                self.canvas.fill(r, mix(t.card, t.text, 9), 6.0);
                self.canvas.fill(Rect::new(r.x, r.y + 7.0, 3.0, r.h - 14.0), t.accent, 1.5);
            }
            self.canvas.line(&label, Rect::new(r.x + 16.0, r.y, r.w - 20.0, r.h), self.font(), t.text, Align::Left);
            self.hit(r, hit);
        }
        panel
    }

    fn confirm_panel(&mut self, what: &Confirm, width: f32, height: f32) -> Rect {
        let t = self.theme;
        let (title, text) = match what {
            Confirm::Messages(ids) => (
                "Delete messages",
                format!("Permanently delete the {} selected message(s)? This cannot be undone.", ids.len()),
            ),
            Confirm::Threads(_, names) => (
                "Delete conversations",
                format!("Permanently delete every message exchanged with {names}? This cannot be undone."),
            ),
        };
        let w = 440.0f32.min(width - 32.0);
        let (_, th) = self.canvas.measure(&text, self.font(), w - 40.0);
        let lh = self.line_height();
        let h = th + lh * 2.0 + 80.0;
        let panel = Rect::new((width - w) / 2.0, (height - h) / 2.0, w, h);
        self.canvas.fill(panel, t.card, 10.0);
        self.canvas.stroke(panel, mix(t.stroke, t.text, 30), 10.0);
        self.hit(panel, Hit::None);
        let heading = Font { size: self.text_size + 2.0, bold: true };
        self.canvas.line(title, Rect::new(panel.x + 20.0, panel.y + 16.0, w - 40.0, lh + 4.0), heading, t.text, Align::Left);
        self.canvas.text(&text, Rect::new(panel.x + 20.0, panel.y + lh + 30.0, w - 40.0, th), self.font(), t.text);
        let by = panel.bottom() - lh - 28.0;
        let cancel = Rect::new(panel.right() - 120.0, by, 100.0, lh + 12.0);
        let delete = Rect::new(cancel.x - 108.0, by, 100.0, lh + 12.0);
        self.button(delete, "Delete", Hit::ConfirmYes, true, false);
        self.button(cancel, "Cancel", Hit::ConfirmNo, true, true);
        panel
    }

    /// Returns where the body starts.
    fn header(&mut self, width: f32) -> f32 {
        let t = self.theme;
        let h = self.line_height() + 14.0;
        let toggle = Rect::new(12.0, 8.0, h, h);
        self.button(toggle, "☰", Hit::TogglePanel, false, false);

        let mut x = width - 12.0;
        let size_name = strings::TEXT_SIZES
            .iter()
            .min_by(|a, b| (a.1 - self.text_size).abs().total_cmp(&(b.1 - self.text_size).abs()))
            .map_or("Medium", |s| s.0);
        let buttons = [
            ("ℹ About".to_string(), Hit::About, false),
            ("👥 Contacts".to_string(), Hit::ShowContacts, false),
            ("💬 Messages".to_string(), Hit::ShowMessages, false),
            ("💳 USSD codes".to_string(), Hit::OpenUssd, false),
            (format!("{size_name} ▾"), Hit::SizeMenu, true),
            (format!("{} ▾", self.theme_name), Hit::ThemeMenu, true),
        ];
        for (label, hit, filled) in buttons {
            let w = self.button_width(&label);
            x -= w;
            self.button(Rect::new(x, 8.0, w, h), &label, hit, filled, false);
            x -= 6.0;
        }

        let modem = self.modem.as_ref().map_or_else(
            || "Demo mode: the modem is not opened and nothing can be sent.".to_string(),
            |m| m.status(),
        );
        let status = Rect::new(toggle.right() + 12.0, 8.0, x - toggle.right() - 16.0, h);
        let mut y = 8.0 + h + 6.0;
        // Too long for the header: give it lines of its own rather than cutting it off.
        if self.canvas.measure(&modem, self.small(), 4000.0).0 <= status.w {
            self.canvas.line(&modem, status, self.small(), t.secondary, Align::Left);
        } else {
            let (_, th) = self.canvas.measure(&modem, self.small(), width - 24.0);
            self.canvas.text(&modem, Rect::new(12.0, y, width - 24.0, th), self.small(), t.secondary);
            y += th + 4.0;
        }
        if !self.status.is_empty() {
            let line = Rect::new(12.0, y, width - 24.0, self.line_height());
            self.canvas.line(&self.status, line, self.small(), t.secondary, Align::Left);
            y = line.bottom() + 4.0;
        }
        if !self.notice.is_empty() {
            // Not dimmed: it appears when nothing is going out, and must not be missed.
            let (_, th) = self.canvas.measure(&self.notice, self.font(), width - 44.0);
            let banner = Rect::new(12.0, y, width - 24.0, th + 12.0);
            self.canvas.fill(banner, 0x7C2D12, 6.0);
            self.canvas.text(&self.notice, Rect::new(22.0, y + 6.0, width - 44.0, th), self.font(), 0xFFE8D5);
            y = banner.bottom() + 6.0;
        }
        y + 4.0
    }

    fn thread_list(&mut self, frame: &mut Frame, r: Rect) {
        let t = self.theme;
        self.card(r);
        let inner = r.inset(10.0);
        let h = self.line_height() + 12.0;
        self.button(Rect::new(inner.x, inner.y, inner.w, h), "+ New message", Hit::NewMessage, true, false);
        let mut y = inner.y + h + GAP;
        self.field(frame, Field::Search, Rect::new(inner.x, y, inner.w, h));
        y += h + GAP;
        if !self.marked_threads.is_empty() {
            let label = format!("Delete {} conversation(s)", self.marked_threads.len());
            self.button(Rect::new(inner.x, y, inner.w, h), &label, Hit::DeleteThreads, true, false);
            y += h + GAP;
        }

        let view = Rect::new(inner.x, y, inner.w, inner.bottom() - y);
        let row = self.line_height() * 2.0 + 18.0;
        let home = self.home();
        let visible = self.visible_threads(&home);
        let content = row * visible.len() as f32;
        self.scroll.list = self.scroll.list.clamp(0.0, (content - view.h).max(0.0));

        self.canvas.push_clip(view);
        for (n, &index) in visible.iter().enumerate() {
            let item = Rect::new(view.x, view.y + n as f32 * row - self.scroll.list, view.w, row - 2.0);
            if item.bottom() < view.y || item.y > view.bottom() {
                continue;
            }
            let thread = self.threads[index].clone();
            let current = self.selected.as_ref() == Some(&thread.peer_key);
            if current || self.marked_threads.contains(&thread.peer_key) {
                self.canvas.fill(item, mix(t.card, t.text, 9), 6.0);
                self.canvas.fill(Rect::new(item.x, item.y + 8.0, 3.0, item.h - 16.0), t.accent, 1.5);
            }
            let has_contact = self.contact_for(&thread.peer_key, &home).is_some();
            let title = self.title_of(&thread, &home);
            let iso = simplesms::phone::country_iso(&thread.address, &home);
            self.avatar(Rect::new(item.x + 8.0, item.y + (item.h - 36.0) / 2.0, 36.0, 36.0), &title, iso, has_contact);

            let x = item.x + 56.0;
            let width = item.right() - x - 8.0;
            let lh = self.line_height();
            let unread = thread.unread > 0;
            let time_width = self.canvas.measure(&thread.time_label(), Font { size: 12.0, bold: false }, 500.0).0 + 4.0;
            let name_font = Font { bold: unread, ..self.font() };
            self.canvas.line(&title, Rect::new(x, item.y + 7.0, width - time_width - 4.0, lh), name_font, t.text, Align::Left);
            self.canvas.line(
                &thread.time_label(),
                Rect::new(item.right() - 8.0 - time_width, item.y + 7.0, time_width, lh),
                Font { size: 12.0, bold: false },
                t.secondary,
                Align::Right,
            );
            let badge = if thread.failed > 0 { 58.0 } else { 0.0 };
            // The preview takes the weight too: a bold number alone is easy to miss.
            let preview_font = Font { bold: unread, ..self.small() };
            self.canvas.line(&thread.preview, Rect::new(x, item.y + 7.0 + lh, width - badge, lh), preview_font, t.secondary, Align::Left);
            if thread.failed > 0 {
                let b = Rect::new(item.right() - 60.0, item.y + 9.0 + lh, 52.0, 18.0);
                self.canvas.fill(b, 0xDC2626, 9.0);
                self.canvas.line("Failed", b, Font { size: 12.0, bold: false }, 0xFFFFFF, Align::Center);
            }
            self.hit(item.clip(view), Hit::Thread(index));
        }
        self.canvas.pop_clip();
        self.scrollbar(view, content, self.scroll.list);
    }

    fn thread(&mut self, frame: &mut Frame, r: Rect) {
        let t = self.theme;
        self.card(r);
        let inner = r.inset(10.0);
        let home = self.home();
        let lh = self.line_height();
        let h = lh + 12.0;
        let thread = self.current().cloned();

        // Heading
        let (title, address) = match (&thread, self.composing_new) {
            (_, true) => ("New message".to_string(), self.fields.text(Field::Recipient)),
            (Some(c), _) => (self.title_of(c, &home), c.address.clone()),
            (None, _) => ("Select a conversation".to_string(), String::new()),
        };
        let mut x = inner.right();
        if thread.is_some() {
            let w = self.button_width("Save to contacts");
            x -= w;
            self.button(Rect::new(x, inner.y, w, h), "Save to contacts", Hit::SaveToContacts, true, false);
            x -= GAP;
        }
        if !self.marked_messages.is_empty() {
            let label = format!("Delete {} message(s)", self.marked_messages.len());
            let w = self.button_width(&label);
            x -= w;
            self.button(Rect::new(x, inner.y, w, h), &label, Hit::DeleteMessages, true, false);
            x -= GAP;
        }
        let heading = Font { size: self.text_size + 2.0, bold: true };
        self.canvas.line(&title, Rect::new(inner.x, inner.y, x - inner.x, lh + 4.0), heading, t.text, Align::Left);

        let iso = simplesms::phone::country_iso(&address, &home);
        let mut sx = inner.x;
        let sy = inner.y + lh + 6.0;
        if !iso.is_empty() {
            self.canvas.flag(iso, Rect::new(sx, sy + (lh - 14.0) / 2.0, 21.0, 14.0));
            let name = country_name(iso);
            let w = self.canvas.measure(&name, self.small(), 500.0).0 + 4.0;
            self.canvas.line(&name, Rect::new(sx + 27.0, sy, w, lh), self.small(), t.secondary, Align::Left);
            sx += 27.0 + w + 10.0;
        }
        let has_contact = thread.as_ref().is_some_and(|c| self.contact_for(&c.peer_key, &home).is_some());
        let subtitle = if self.composing_new {
            "Enter the recipient's number".to_string()
        } else if has_contact {
            simplesms::phone::to_display(&address, &home)
        } else {
            String::new()
        };
        self.canvas.line(&subtitle, Rect::new(sx, sy, inner.right() - sx, lh), self.small(), t.secondary, Align::Left);
        let top = sy + lh + GAP;

        if thread.is_none() && !self.composing_new {
            return;
        }

        // Composer, laid out from the bottom up
        let body = self.fields.text(Field::Composer);
        let info = simplesms::segments::measure(&body);
        let counter_font = Font { size: (self.text_size - 4.0).max(10.0), bold: false };
        let warning_height = if info.unicode {
            self.canvas.measure(strings::UNICODE_WARNING, counter_font, inner.w).1
        } else {
            0.0
        };
        let counter_height = counter_font.size * 1.5;
        let mut bottom = inner.bottom();
        if info.unicode {
            bottom -= warning_height;
            self.canvas.text(strings::UNICODE_WARNING, Rect::new(inner.x, bottom, inner.w, warning_height), counter_font, if t.dark { 0xE0A030 } else { 0x8A4B00 });
        }
        bottom -= counter_height;
        let encoding = if info.unicode { "Unicode" } else { "GSM-7" };
        let counter = format!("{} characters · {} segment(s) · {encoding}", info.characters, info.segments);
        self.canvas.line(&counter, Rect::new(inner.x, bottom, inner.w, counter_height), counter_font, t.secondary, Align::Left);
        bottom -= 4.0;

        let composer_height = self.composer_height.min((bottom - top) * 0.6);
        let row = Rect::new(inner.x, bottom - composer_height, inner.w, composer_height);
        let emoji = Rect::new(row.x, row.bottom() - 40.0, 40.0, 40.0);
        self.canvas.fill(emoji, mix(t.card, t.text, 6), 20.0);
        self.canvas.line("🙂", emoji, Font { size: 18.0, bold: false }, t.text, Align::Center);
        self.hit(emoji, Hit::Emoji);
        let send = Rect::new(row.right() - 40.0, row.bottom() - 40.0, 40.0, 40.0);
        self.canvas.fill(send, t.accent, 20.0);
        self.canvas.line("➤", send, Font { size: 16.0, bold: false }, 0xFFFFFF, Align::Center);
        self.hit(send, Hit::Send);
        let later = Rect::new(send.x - 48.0, send.y, 40.0, 40.0);
        self.canvas.fill(later, mix(t.card, t.text, 6), 20.0);
        self.canvas.line("🕒", later, Font { size: 18.0, bold: false }, t.text, Align::Center);
        self.hit(later, Hit::ScheduleOpen);
        self.field(frame, Field::Composer, Rect::new(row.x + 48.0, row.y, row.w - 144.0, row.h));
        let mut edge = row.y;

        if self.composing_new {
            edge -= h + GAP;
            self.field(frame, Field::Recipient, Rect::new(inner.x, edge, inner.w.min(360.0), h));
        }

        edge -= 12.0;
        self.hit(Rect::new(inner.x, edge, inner.w, 12.0), Hit::ComposerSizer);
        self.canvas.fill(Rect::new(inner.x, edge + 5.0, inner.w, 1.0), t.stroke, 0.0);

        self.bubbles(Rect::new(inner.x, top, inner.w, edge - top));
    }

    /// Height of a bubble and the size of its text.
    fn bubble_size(&self, m: &Message, max_width: f32) -> (f32, f32, f32) {
        let font = Font { bold: m.is_unread(), ..self.font() };
        let (tw, th) = self.canvas.measure(&m.body, font, max_width - 28.0);
        let meta_width = self.canvas.measure(&self.meta(m), Font { size: 11.0, bold: false }, 1000.0).0;
        let mut width = tw.max(meta_width);
        let mut height = th + 10.0 * 2.0 + 20.0;
        if m.status == Status::Failed || is_scheduled(m) {
            width = width.max(meta_width + 80.0);
            height += 6.0;
        }
        if !m.error.is_empty() {
            let (ew, eh) = self.canvas.measure(&m.error, self.small(), max_width - 28.0);
            width = width.max(ew);
            height += eh + 4.0;
        }
        ((width + 28.0).min(max_width), height, th)
    }

    fn meta(&self, m: &Message) -> String {
        let status = match m.status {
            Status::Pending => "   Pending",
            Status::Sending => "   Sending",
            Status::Sent => "   Sent",
            Status::Failed => "   Failed",
            Status::Received => "",
        };
        match m.scheduled_at.filter(|_| is_scheduled(m)) {
            Some(at) => format!("Scheduled for {}", at.with_timezone(&chrono::Local).format("%d/%m/%Y %H:%M")),
            None => format!("{}{status}", m.time_label()),
        }
    }

    fn bubbles(&mut self, view: Rect) {
        let messages = std::mem::take(&mut self.messages);
        let max = (view.w - 8.0).min(620.0);
        let sizes: Vec<_> = messages.iter().map(|m| self.bubble_size(m, max)).collect();
        let content: f32 = sizes.iter().map(|s| s.1 + 10.0).sum();
        self.scroll.thread = self.scroll.thread.clamp(0.0, (content - view.h).max(0.0));

        self.canvas.push_clip(view);
        // Short threads start at the top; long ones are anchored to the newest message.
        let mut y = if content <= view.h { view.y } else { view.bottom() - content + self.scroll.thread };
        for (m, &(w, h, text_height)) in messages.iter().zip(&sizes) {
            let x = if m.is_incoming() { view.x + 2.0 } else { view.right() - w - 8.0 };
            let bubble = Rect::new(x, y + 5.0, w, h);
            y += h + 10.0;
            if bubble.bottom() < view.y || bubble.y > view.bottom() {
                continue;
            }
            let colour = if m.is_incoming() { self.theme.incoming } else { self.theme.outgoing };
            self.canvas.fill(bubble, colour, 16.0);
            if self.marked_messages.contains(&m.id) {
                self.canvas.stroke(bubble.inset(-2.0), self.theme.text, 18.0);
            }
            self.hit(bubble.clip(view), Hit::Message(m.id));

            let tx = bubble.x + 14.0;
            let tw = bubble.w - 28.0;
            let font = Font { bold: m.is_unread(), ..self.font() };
            self.canvas.text(&m.body, Rect::new(tx, bubble.y + 10.0, tw + 1.0, text_height), font, 0xFFFFFF);
            let mut ty = bubble.y + 10.0 + text_height + 4.0;
            let faint = mix(colour, 0xFFFFFF, 75);
            let meta = self.meta(m);
            self.canvas.line(&meta, Rect::new(tx, ty, tw, 16.0), Font { size: 11.0, bold: false }, faint, Align::Left);
            if m.status == Status::Failed {
                let retry = Rect::new(bubble.right() - 76.0, ty - 2.0, 62.0, 22.0);
                self.canvas.fill(retry, mix(colour, 0xFFFFFF, 25), 6.0);
                self.canvas.line("Retry", retry, Font { size: 12.0, bold: false }, 0xFFFFFF, Align::Center);
                self.hit(retry.clip(view), Hit::Retry(m.id));
                ty += 6.0;
            }
            if is_scheduled(m) {
                let cancel = Rect::new(bubble.right() - 76.0, ty - 2.0, 62.0, 22.0);
                self.canvas.fill(cancel, mix(colour, 0xFFFFFF, 25), 6.0);
                self.canvas.line("Cancel", cancel, Font { size: 12.0, bold: false }, 0xFFFFFF, Align::Center);
                self.hit(cancel.clip(view), Hit::Unschedule(m.id));
                ty += 6.0;
            }
            if !m.error.is_empty() {
                let eh = bubble.bottom() - ty - 24.0;
                self.canvas.text(&m.error, Rect::new(tx, ty + 18.0, tw + 1.0, eh), self.small(), 0xFFD4D4);
            }
        }
        self.canvas.pop_clip();
        self.scrollbar(view, content, content - view.h - self.scroll.thread);
        self.messages = messages;
    }

    fn contact_list(&mut self, r: Rect) {
        let t = self.theme;
        self.card(r);
        let inner = r.inset(10.0);
        let h = self.line_height() + 12.0;
        self.button(Rect::new(inner.x, inner.y, inner.w, h), "+ Add contact", Hit::AddContact, true, false);
        let y = inner.y + h + GAP;
        let view = Rect::new(inner.x, y, inner.w, inner.bottom() - y);
        let lh = self.line_height();
        let row = lh * 3.0 + 14.0;
        let content = row * self.contacts.len() as f32;
        self.scroll.list = self.scroll.list.clamp(0.0, (content - view.h).max(0.0));
        let home = self.home();
        let contacts = self.contacts.clone();
        self.canvas.push_clip(view);
        for (i, c) in contacts.iter().enumerate() {
            let item = Rect::new(view.x, view.y + i as f32 * row - self.scroll.list, view.w, row - 2.0);
            if item.bottom() < view.y || item.y > view.bottom() {
                continue;
            }
            if self.editing == Some(c.id) {
                self.canvas.fill(item, mix(t.card, t.text, 9), 6.0);
            }
            let name = c.display_name(&home);
            let phone = simplesms::phone::to_display(&c.phone, &home);
            let iso = simplesms::phone::country_iso(&c.phone, &home);
            self.avatar(Rect::new(item.x + 8.0, item.y + 8.0, 36.0, 36.0), &name, iso, true);
            let x = item.x + 58.0;
            let w = item.right() - x - 8.0;
            self.canvas.line(&name, Rect::new(x, item.y + 6.0, w, lh), Font { bold: true, ..self.font() }, t.text, Align::Left);
            self.canvas.line(&phone, Rect::new(x, item.y + 6.0 + lh, w, lh), self.small(), t.secondary, Align::Left);
            self.canvas.line(&c.note, Rect::new(x, item.y + 6.0 + lh * 2.0, w, lh), self.small(), t.secondary, Align::Left);
            self.hit(item.clip(view), Hit::Contact(i));
        }
        self.canvas.pop_clip();
        self.scrollbar(view, content, self.scroll.list);
    }

    fn contact_form(&mut self, frame: &mut Frame, r: Rect) {
        let t = self.theme;
        self.card(r);
        if self.editing.is_none() {
            return;
        }
        let view = r.inset(10.0);
        let lh = self.line_height();
        let h = lh + 12.0;
        let w = view.w.min(560.0);
        let content = (lh + 14.0)
            + CONTACT_FIELDS.iter().map(|f| lh + h * f.2 + 12.0).sum::<f32>()
            + h
            + lh
            + 16.0;
        self.scroll.form = self.scroll.form.clamp(0.0, (content - view.h).max(0.0));
        let mut y = view.y - self.scroll.form;
        self.canvas.push_clip(view);
        self.canvas.line("Contact details", Rect::new(view.x, y, w, lh + 4.0), Font { size: self.text_size + 2.0, bold: true }, t.text, Align::Left);
        y += lh + 14.0;
        for (field, label, tall) in CONTACT_FIELDS {
            self.canvas.line(label, Rect::new(view.x, y, w, lh), self.small(), t.secondary, Align::Left);
            let box_rect = Rect::new(view.x, y + lh, w, h * tall);
            // A box half out of view would show its edit control outside the card.
            if box_rect.y >= view.y && box_rect.bottom() <= view.bottom() {
                self.field(frame, field, box_rect);
            }
            y += lh + h * tall + 12.0;
        }
        let save = Rect::new(view.x, y, 100.0, h);
        let delete = Rect::new(save.right() + GAP, y, 100.0, h);
        let cancel = Rect::new(delete.right() + GAP, y, 100.0, h);
        for (rect, label, hit, primary) in [
            (save, "Save", Hit::ContactSave, true),
            (delete, "Delete", Hit::ContactDelete, false),
            (cancel, "Cancel", Hit::ContactCancel, false),
        ] {
            if rect.y >= view.y && rect.bottom() <= view.bottom() {
                self.button(rect, label, hit, true, primary);
            }
        }
        self.canvas.line(&self.contact_status, Rect::new(view.x, y + h + 8.0, w, lh), self.small(), t.secondary, Align::Left);
        self.canvas.pop_clip();
        self.scrollbar(view, content, self.scroll.form);
    }

    fn ussd_panel(&mut self, frame: &mut Frame, width: f32, height: f32) {
        let t = self.theme;
        let lh = self.line_height();
        let h = lh + 12.0;
        let w = 440.0f32.min(width - 24.0);
        let r = Rect::new(width - w - 12.0, 48.0, w, height - 60.0);
        // Edit controls always sit above drawing, so hide any the panel covers.
        frame.fields.retain(|(_, f)| f.clip(r).w == 0.0 || f.clip(r).h == 0.0);
        self.canvas.fill(r, t.card, 8.0);
        self.canvas.stroke(r, mix(t.stroke, t.text, 20), 8.0);
        self.hit(r, Hit::None);
        let inner = r.inset(12.0);
        let waiting = self.ussd.active.as_ref().is_some_and(|a| a.waiting);
        let menu = self.ussd.active.as_ref().is_some_and(|a| !a.waiting);

        let heading = Font { size: self.text_size + 2.0, bold: true };
        self.canvas.line("USSD codes", Rect::new(inner.x, inner.y, inner.w, lh + 4.0), heading, t.text, Align::Left);
        let mut y = inner.y + lh + 12.0;

        let send = Rect::new(inner.right() - 90.0, y, 90.0, h);
        self.field(frame, Field::Ussd, Rect::new(inner.x, y, inner.w - 98.0, h));
        match (waiting, menu) {
            (true, _) => self.button(send, "Cancel", Hit::UssdCancel, true, false),
            (_, true) => self.button(send, "End", Hit::UssdCancel, true, false),
            _ => self.button(send, "Send", Hit::UssdSend, true, true),
        }
        y += h + GAP;

        let save = self.button_width("Save favourite");
        self.field(frame, Field::UssdName, Rect::new(inner.x, y, inner.w - save - GAP, h));
        self.button(Rect::new(inner.right() - save, y, save, h), "Save favourite", Hit::UssdFavourite, true, false);
        y += h + GAP;

        let code = self.balance_code();
        let use_label = "Use typed code";
        let use_width = self.button_width(use_label);
        let balance = if code.is_empty() { "Balance check: not set".to_string() } else { format!("Balance check: {code}") };
        self.canvas.line(&balance, Rect::new(inner.x, y, inner.w - use_width - GAP, h), self.small(), t.secondary, Align::Left);
        self.button(Rect::new(inner.right() - use_width, y, use_width, h), use_label, Hit::UssdUseForBalance, true, false);
        y += h + GAP;

        if menu {
            self.field(frame, Field::UssdAnswer, Rect::new(inner.x, y, inner.w - 98.0, h));
            self.button(Rect::new(inner.right() - 90.0, y, 90.0, h), "Reply", Hit::UssdAnswer, true, true);
            y += h + GAP;
        }
        self.canvas.fill(Rect::new(inner.x, y, inner.w, 1.0), t.stroke, 0.0);
        y += GAP;

        // The reply and the two lists scroll together.
        let view = Rect::new(inner.x, y, inner.w, inner.bottom() - y);
        let top = view.y - self.scroll.ussd;
        let mut y = top;
        self.canvas.push_clip(view);
        let message = if waiting { "Waiting for the network…".to_string() } else { self.ussd.message.clone() };
        if !message.is_empty() {
            let (_, th) = self.canvas.measure(&message, self.font(), view.w - 8.0);
            self.canvas.text(&message, Rect::new(view.x, y, view.w - 8.0, th), self.font(), t.text);
            y += th + GAP;
            if !waiting {
                let copy = Rect::new(view.x, y, self.button_width("Copy"), h);
                if copy.y >= view.y && copy.bottom() <= view.bottom() {
                    self.button(copy, "Copy", Hit::UssdCopy, true, false);
                }
                y += h + GAP;
            }
            y += GAP;
        }

        let favourites = self.ussd.favourites.clone();
        if !favourites.is_empty() {
            self.canvas.line("Favourites", Rect::new(view.x, y, view.w, lh), Font { bold: true, ..self.small() }, t.secondary, Align::Left);
            y += lh + 4.0;
            for (i, f) in favourites.iter().enumerate() {
                let row = Rect::new(view.x, y, view.w - 8.0, h);
                let label = if f.name.is_empty() { f.code.clone() } else { format!("{}   {}", f.name, f.code) };
                self.canvas.fill(row, mix(t.card, t.text, 6), 6.0);
                self.canvas.line(&label, Rect::new(row.x + 10.0, row.y, row.w - h - 14.0, h), self.font(), t.text, Align::Left);
                let forget = Rect::new(row.right() - h, row.y, h, h);
                self.canvas.line("✕", forget, self.small(), t.secondary, Align::Center);
                self.hit(row.clip(view), Hit::UssdPick(i));
                self.hit(forget.clip(view), Hit::UssdForget(i));
                y += h + 4.0;
            }
            y += GAP;
        }

        let history = self.ussd.history.clone();
        if !history.is_empty() {
            let clear = Rect::new(view.right() - 8.0 - self.button_width("Clear"), y, self.button_width("Clear"), lh + 4.0);
            self.canvas.line("Recent replies", Rect::new(view.x, y, view.w, lh + 4.0), Font { bold: true, ..self.small() }, t.secondary, Align::Left);
            if clear.y >= view.y && clear.bottom() <= view.bottom() {
                self.button(clear, "Clear", Hit::UssdClearHistory, true, false);
            }
            y += lh + 8.0;
            for (i, e) in history.iter().enumerate() {
                let row = Rect::new(view.x, y, view.w - 8.0, lh * 2.0 + 8.0);
                let title = format!("{}   {}", e.code, e.time);
                let preview = e.reply.replace('\n', " ");
                self.canvas.fill(row, mix(t.card, t.text, 6), 6.0);
                self.canvas.line(&title, Rect::new(row.x + 10.0, row.y + 4.0, row.w - 20.0, lh), self.small(), t.secondary, Align::Left);
                self.canvas.line(&preview, Rect::new(row.x + 10.0, row.y + 4.0 + lh, row.w - 20.0, lh), self.small(), t.text, Align::Left);
                self.hit(row.clip(view), Hit::UssdShow(i));
                y += row.h + 4.0;
            }
        }
        self.canvas.pop_clip();
        let content = y - top;
        self.scroll.ussd = self.scroll.ussd.clamp(0.0, (content - view.h).max(0.0));
        self.scrollbar(view, content, self.scroll.ussd);
    }

    fn schedule_panel(&mut self, frame: &mut Frame, right: Rect) -> Rect {
        let t = self.theme;
        let lh = self.line_height();
        let h = lh + 12.0;
        let w = 340.0f32.min(right.w - 20.0);
        let height = h * 3.0 + lh * 3.0 + 56.0;
        let anchor = self.hits.iter().find(|(_, hit)| *hit == Hit::ScheduleOpen).map_or(right, |(r, _)| *r);
        // Above the message box, which would otherwise be hidden behind it.
        let top = frame.fields.iter().find(|(f, _)| *f == Field::Composer).map_or(anchor.y, |(_, r)| r.y - 8.0);
        let panel = Rect::new(right.right() - w - 10.0, (top - height - 8.0).max(8.0), w, height);
        // Edit controls always sit above drawing, so hide any the panel covers.
        frame.fields.retain(|(_, f)| f.clip(panel).w == 0.0 || f.clip(panel).h == 0.0);
        self.canvas.fill(panel, t.card, 8.0);
        self.canvas.stroke(panel, mix(t.stroke, t.text, 20), 8.0);
        self.hit(panel, Hit::None);
        let inner = panel.inset(12.0);
        let half = (inner.w - GAP) / 2.0;

        self.canvas.line("Send later", Rect::new(inner.x, inner.y, inner.w, lh), Font { bold: true, ..self.font() }, t.text, Align::Left);
        let mut y = inner.y + lh + GAP;
        self.button(Rect::new(inner.x, y, half, h), "In 1 hour", Hit::ScheduleIn(1), true, false);
        self.button(Rect::new(inner.x + half + GAP, y, half, h), "Tomorrow 9:00", Hit::ScheduleTomorrow, true, false);
        y += h + GAP;
        self.canvas.line("Date", Rect::new(inner.x, y, half, lh), self.small(), t.secondary, Align::Left);
        self.canvas.line("Time", Rect::new(inner.x + half + GAP, y, half, lh), self.small(), t.secondary, Align::Left);
        y += lh + 2.0;
        self.field(frame, Field::ScheduleDate, Rect::new(inner.x, y, half, h));
        self.field(frame, Field::ScheduleTime, Rect::new(inner.x + half + GAP, y, half, h));
        y += h + GAP;
        self.button(Rect::new(inner.x, y, inner.w, h), "Schedule", Hit::ScheduleConfirm, true, true);
        y += h + 6.0;
        let note = if self.schedule_error.is_empty() { "The app must be running then." } else { &self.schedule_error };
        let colour = if self.schedule_error.is_empty() { t.secondary } else { 0xE5484D };
        self.canvas.line(note, Rect::new(inner.x, y, inner.w, lh), self.small(), colour, Align::Left);
        panel
    }

    fn about_panel(&mut self, width: f32, height: f32) -> Rect {
        const PUNS: [&str; 6] = [
            "Text appeal, straight from your own SIM.",
            "About 2 MB. We went on a diet so your disk didn't have to.",
            "Send later: professional procrastination, now with a timestamp.",
            "USSD codes: some providers answer. The rest are playing hard to *#.",
            "No cloud, no account, no drama. The only thing in the air is your signal.",
            "We never leave you on read. We can't: SMS doesn't tell.",
        ];
        let t = self.theme;
        let lh = self.line_height();
        let w = 460.0f32.min(width - 32.0);
        let text_width = w - 40.0;
        let heights: Vec<f32> = PUNS.iter().map(|p| self.canvas.measure(p, self.font(), text_width).1).collect();
        let h = (heights.iter().sum::<f32>() + PUNS.len() as f32 * GAP + lh * 8.0 + 84.0).min(height - 16.0);
        let panel = Rect::new((width - w) / 2.0, (height - h) / 2.0, w, h);
        self.canvas.fill(panel, t.card, 10.0);
        self.canvas.stroke(panel, mix(t.stroke, t.text, 30), 10.0);
        self.hit(panel, Hit::None);
        let x = panel.x + 20.0;
        let mut y = panel.y + 18.0;

        let heading = Font { size: self.text_size + 8.0, bold: true };
        self.canvas.line("💬 Simple SMS", Rect::new(x, y, text_width, lh * 1.6), heading, t.text, Align::Left);
        y += lh * 1.6 + 2.0;
        let version = concat!("Version ", env!("CARGO_PKG_VERSION"));
        self.canvas.line(version, Rect::new(x, y, text_width, lh), self.small(), t.secondary, Align::Left);
        y += lh + 14.0;
        for (pun, ph) in PUNS.iter().zip(heights) {
            self.canvas.text(pun, Rect::new(x, y, text_width, ph), self.font(), t.text);
            y += ph + GAP;
        }
        y += 6.0;
        let credit = "Made by godgeous, with Claude. Free and open source (MIT).";
        self.canvas.line(credit, Rect::new(x, y, text_width, lh), self.small(), t.secondary, Align::Left);
        y += lh;
        let star = "Found it useful? Toss us a ⭐ on GitHub. It costs less than an SMS and there are no roaming charges.";
        let (_, star_height) = self.canvas.measure(star, self.small(), text_width);
        self.canvas.text(star, Rect::new(x, y + 4.0, text_width, star_height), self.small(), t.text);
        let button = lh + 12.0;
        let site = self.button_width("View on GitHub");
        self.button(Rect::new(x, panel.bottom() - button - 16.0, site, button), "View on GitHub", Hit::Website, true, true);
        panel
    }

    fn emoji_panel(&mut self, right: Rect) -> Rect {
        let t = self.theme;
        let h = 300.0f32.min(right.h - 80.0);
        let anchor = self
            .hits
            .iter()
            .find(|(_, hit)| *hit == Hit::Emoji)
            .map_or(right, |(r, _)| *r);
        let panel = Rect::new(anchor.x, anchor.y - h - 8.0, 368.0, h);
        self.canvas.fill(panel, t.card, 8.0);
        self.canvas.stroke(panel, mix(t.stroke, t.text, 20), 8.0);
        self.hit(panel, Hit::None);
        let view = panel.inset(8.0);
        let cell = 35.0;
        let content: f32 = strings::EMOJI
            .iter()
            .map(|(_, list)| 24.0 + (list.split(' ').count() as f32 / 10.0).ceil() * cell + 8.0)
            .sum();
        self.scroll.emoji = self.scroll.emoji.clamp(0.0, (content - view.h).max(0.0));
        let mut y = view.y - self.scroll.emoji;
        self.canvas.push_clip(view);
        for (name, list) in strings::EMOJI {
            self.canvas.line(name, Rect::new(view.x, y, view.w, 24.0), Font { size: 13.0, bold: true }, t.secondary, Align::Left);
            y += 24.0;
            for (i, emoji) in list.split(' ').enumerate() {
                let r = Rect::new(view.x + (i % 10) as f32 * cell, y + (i / 10) as f32 * cell, cell, cell);
                if r.bottom() > view.y && r.y < view.bottom() {
                    self.canvas.line(emoji, r, Font { size: 22.0, bold: false }, t.text, Align::Center);
                    self.hit(r.clip(view), Hit::EmojiPick(emoji.to_string()));
                }
            }
            y += (list.split(' ').count() as f32 / 10.0).ceil() * cell + 8.0;
        }
        self.canvas.pop_clip();
        self.scrollbar(view, content, self.scroll.emoji);
        panel
    }
}

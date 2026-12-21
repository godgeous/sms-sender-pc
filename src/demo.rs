//! Invented data for trying the interface without a modem. The numbers are from the range
//! Ofcom reserves for fiction.

use chrono::Duration;

use crate::model::{now, Contact, Message, Status};
use crate::repo::{Repo, Result, COUNTRY_SETTING};

pub fn seed(repo: &mut Repo) -> Result<()> {
    if !repo.conversations()?.is_empty() {
        return Ok(());
    }
    repo.set_setting(COUNTRY_SETTING, "44")?;
    repo.apply_country("44")?;

    for (title, family, given, phone, address, note) in [
        ("Ms.", "Nguyễn", "Minh Anh", "07700 900123", "41 Bridge Street, Cambridge", "Project lead"),
        ("Dr.", "Tanaka", "Yuki", "+44 7700 900456", "Unit 8, Riverside Park, Leeds", ""),
        ("", "Kim", "Ji-woo", "07700 900781", "", "On site until Friday"),
    ] {
        // Only fails for a duplicate, which cannot happen in an empty database.
        let _ = repo.save_contact(&Contact {
            id: 0,
            title: title.into(),
            family_name: family.into(),
            given_name: given.into(),
            phone: phone.into(),
            address: address.into(),
            note: note.into(),
        });
    }

    let start = now() - Duration::hours(26);
    let (me, anh, yuki, kim) = ("", "07700 900123", "+44 7700 900456", "07700 900781");
    for (peer, incoming, minutes, unread, body) in [
        (anh, true, 0, false, "Are we still on for the 10am walkthrough?"),
        (anh, false, 4, false, "Yes — I'll bring the printed layouts."),
        (anh, true, 9, false, "Perfect. Room 2 is booked until noon."),
        (anh, false, 24 * 60, false, "Just landed. Heading over now 👍"),
        (anh, true, 24 * 60 + 6, false, "No rush, kettle's on."),
        (yuki, false, 180, false, "Sent the revised figures to your inbox."),
        (yuki, true, 240, false, "Got them, thanks. One question on table 4."),
        (kim, true, 22 * 60, true, "Site access sorted for tomorrow."),
        ("VODAFONE", true, 12 * 60, true, "You have used 80% of your data allowance."),
    ] {
        let at = start + Duration::minutes(minutes);
        let mut m = if incoming {
            Message::incoming(peer, me, body, at)
        } else {
            let mut m = Message::outgoing(peer, body);
            (m.created_at, m.status) = (at, Status::Sent);
            m
        };
        m.sent_at = Some(at);
        m.read_at = (!unread).then_some(at);
        repo.insert(&m)?;
    }

    let mut failed = Message::outgoing(kim, "Can you confirm the delivery window?");
    failed.created_at = start + Duration::hours(14);
    failed.status = Status::Failed;
    failed.retry_count = 3;
    failed.error = "Modem reported: network temporarily unavailable".into();
    repo.insert(&failed)?;
    Ok(())
}

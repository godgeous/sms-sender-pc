//! The WWAN modem, through Windows.Devices.Sms.

use std::sync::{Arc, Mutex};

use simplesms::model::{now, Message, Time};
use simplesms::queue::{lock, SharedRepo};
use simplesms::send::{classify, SendResult};
use windows::core::{AgileReference, HSTRING};
use windows::Devices::Sms::*;
use windows::Foundation::TypedEventHandler;

/// Stable id, so a registration orphaned by a crash can be found and released.
const REGISTRATION_ID: &str = "SimpleSMS.Rust.Receive";

struct State {
    device: Option<AgileReference<SmsDevice2>>,
    registration: Option<AgileReference<SmsMessageRegistration>>,
    /// What to show in the status line.
    status: String,
}

pub enum ModemEvent {
    Incoming(Message),
    Changed,
    /// A send was refused with no reason, which usually means no credit is left.
    Refused,
}

pub type Notify = Arc<dyn Fn(ModemEvent) + Send + Sync>;

pub struct Modem {
    repo: SharedRepo,
    notify: Notify,
    state: Mutex<State>,
    /// The health check and a send must not register at the same time.
    connecting: Mutex<()>,
}

impl Modem {
    pub fn new(repo: SharedRepo, notify: Notify) -> Arc<Self> {
        let state = State { device: None, registration: None, status: "Checking modem...".into() };
        Arc::new(Self { repo, notify, state: Mutex::new(state), connecting: Mutex::new(()) })
    }

    pub fn status(&self) -> String {
        self.state().status.clone()
    }

    /// The open modem, usable from the calling thread.
    fn device(&self) -> Option<SmsDevice2> {
        let agile = self.state().device.clone();
        agile.and_then(|a| a.resolve().ok())
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Opens the modem if needed and makes sure incoming messages reach us. Also the periodic
    /// health check, because a dead registration raises nothing.
    pub fn connect(self: &Arc<Self>) {
        let _one_at_a_time = self.connecting.lock().unwrap_or_else(|p| p.into_inner());
        let before = self.status();
        let found = self.device();
        // Touching the device is what surfaces a dead handle.
        let alive = found.as_ref().is_some_and(|d| d.DeviceStatus().is_ok());
        if !alive {
            self.reset();
            match SmsDevice2::GetDefault() {
                Ok(device) => {
                    self.adopt_country(&device);
                    match AgileReference::new(&device) {
                        Ok(agile) => self.state().device = Some(agile),
                        Err(e) => self.state().status = format!("Modem unavailable: {}", e.message()),
                    }
                }
                Err(e) => {
                    let code = match e.code().0 {
                        0 => String::new(),
                        c => format!(" (0x{c:08X})"),
                    };
                    self.state().status =
                        format!("Modem unavailable: check that the SIM is inserted and mobile broadband is on{code}");
                }
            }
        }
        // A driver reset or airplane mode can drop the registration without a word.
        if self.state().registration.is_some() && !registered() {
            self.state().registration = None;
        }
        let needs_registration = {
            let s = self.state();
            s.device.is_some() && s.registration.is_none()
        };
        if needs_registration {
            self.register();
        }
        if self.status() != before {
            (self.notify)(ModemEvent::Changed);
        }
    }

    fn reset(&self) {
        let registration = {
            let mut s = self.state();
            s.device = None;
            s.registration.take()
        };
        if let Some(Ok(r)) = registration.map(|a| a.resolve()) {
            // Fails only when Windows has already dropped it.
            let _ = r.Unregister();
        }
    }

    /// The service centre address is always international, so it names the SIM's country.
    fn adopt_country(&self, device: &SmsDevice2) {
        let address = |a: windows::core::Result<HSTRING>| a.map(|s| s.to_string_lossy()).unwrap_or_default();
        let code = simplesms::calling_codes::from_international(&address(device.SmscAddress()))
            .or_else(|| simplesms::calling_codes::from_international(&address(device.AccountPhoneNumber())));
        let mut repo = lock(&self.repo);
        let chosen = repo.setting(simplesms::repo::COUNTRY_SETTING).unwrap_or_default();
        if let Some(code) = code.filter(|_| !simplesms::calling_codes::is_known(&chosen)) {
            // A convenience: on failure the region default stays in use.
            let _ = repo.apply_country(code);
        }
    }

    fn register(self: &Arc<Self>) {
        // A crash leaves the old registration behind, and it blocks a new one.
        if let Ok(all) = SmsMessageRegistration::AllRegistrations() {
            for old in all {
                if old.Id().is_ok_and(|id| id.to_string_lossy() == REGISTRATION_ID) {
                    let _ = old.Unregister();
                }
            }
        }
        let mut failures = Vec::new();
        // Peek leaves a copy for the built-in app. AcceptImmediately is always denied.
        for (name, action) in [("Peek", SmsFilterActionType::Peek), ("Accept", SmsFilterActionType::Accept)] {
            match self.try_register(action) {
                Ok(registration) => {
                    let agile = AgileReference::new(&registration).ok();
                    let mut s = self.state();
                    s.registration = agile;
                    s.status = format!("Modem ready - send + receive ({name})");
                    return;
                }
                Err(e) => failures.push(format!("{name}=0x{:08X}", e.code().0)),
            }
        }
        self.state().status = format!("Modem ready - send only: {}", failures.join(", "));
    }

    fn try_register(self: &Arc<Self>, action: SmsFilterActionType) -> windows::core::Result<SmsMessageRegistration> {
        let rules = SmsFilterRules::CreateFilterRules(action)?;
        rules.Rules()?.Append(&SmsFilterRule::CreateFilterRule(SmsMessageType::Text)?)?;
        let registration = SmsMessageRegistration::Register(&HSTRING::from(REGISTRATION_ID), &rules)?;
        let weak = Arc::downgrade(self);
        registration.MessageReceived(&TypedEventHandler::new(move |_, details| {
            if let (Some(modem), Some(details)) = (weak.upgrade(), windows::core::Ref::as_ref(&details)) {
                modem.received(details);
            }
            Ok(())
        }))?;
        Ok(registration)
    }

    fn received(&self, details: &SmsMessageReceivedTriggerDetails) {
        let Ok(text) = details.TextMessage() else { return };
        let body = text.Body().map(|s| s.to_string_lossy()).unwrap_or_default();
        if body.trim().is_empty() {
            return;
        }
        let from = text.From().map(|s| s.to_string_lossy()).unwrap_or_default();
        let to = text.To().map(|s| s.to_string_lossy()).unwrap_or_default();
        // An empty sender would file the message as one of ours.
        let from = if from.is_empty() { "Unknown".to_string() } else { from };
        let at = text.Timestamp().ok().and_then(|t| from_ticks(t.UniversalTime)).unwrap_or_else(now);
        let mut message = Message::incoming(&from, &to, &body, at);
        let saved = lock(&self.repo).insert(&message);
        match saved {
            Ok(id) => {
                message.id = id;
                (self.notify)(ModemEvent::Incoming(message));
            }
            Err(e) => {
                self.state().status = format!("Could not save an incoming message: {e}");
                (self.notify)(ModemEvent::Changed);
            }
        }
    }

    /// Blocks until the modem answers; call from the queue thread only.
    pub fn send(self: &Arc<Self>, message: &Message) -> SendResult {
        self.connect();
        let Some(device) = self.device() else {
            return SendResult::NotReady(self.status());
        };
        match self.try_send(&device, message) {
            Ok(result) => result,
            Err(e) => {
                // The handle can outlive the hardware; acquire it again next time.
                self.reset();
                SendResult::Transient(format!("{} (0x{:08X})", e.message(), e.code().0))
            }
        }
    }

    fn try_send(&self, device: &SmsDevice2, message: &Message) -> windows::core::Result<SendResult> {
        let status = device.DeviceStatus()?;
        if status != SmsDeviceStatus::Ready {
            return Ok(SendResult::NotReady(format!("Modem is not ready to send (status={}).", status.0)));
        }
        let outgoing = SmsTextMessage2::new()?;
        outgoing.SetTo(&HSTRING::from(&message.to))?;
        outgoing.SetBody(&HSTRING::from(&message.body))?;
        outgoing.SetEncoding(if simplesms::segments::requires_unicode(&message.body) {
            SmsEncoding::Unicode
        } else {
            SmsEncoding::Optimal
        })?;
        let result = device.SendMessageAndGetResultAsync(&outgoing)?.join()?;
        if result.IsSuccessful()? {
            return Ok(SendResult::Sent);
        }
        let error = result.ModemErrorCode()?;
        let cause = result.NetworkCauseCode()?;
        let transient = result.IsErrorTransient()?;
        let description = format!("Send rejected: modem={}, network={cause}, transient={transient}", error.0);
        if error == SmsModemErrorCode::Other && cause == 0 {
            (self.notify)(ModemEvent::Refused);
        }
        Ok(classify(error == SmsModemErrorCode::Other, cause, transient, description))
    }
}

/// False only when Windows answers and ours is not in the list.
fn registered() -> bool {
    let Ok(all) = SmsMessageRegistration::AllRegistrations() else { return true };
    all.into_iter().any(|r| r.Id().is_ok_and(|id| id.to_string_lossy() == REGISTRATION_ID))
}

/// Windows counts 100 ns ticks from 1601.
fn from_ticks(ticks: i64) -> Option<Time> {
    const EPOCH_DIFFERENCE: i64 = 116_444_736_000_000_000;
    let since_unix = ticks.checked_sub(EPOCH_DIFFERENCE).filter(|t| *t > 0)?;
    Time::from_timestamp(since_unix / 10_000_000, (since_unix % 10_000_000) as u32 * 100)
}

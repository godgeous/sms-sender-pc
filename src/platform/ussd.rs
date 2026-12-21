//! One USSD conversation, on a thread of its own so that menus can be answered.

use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;

use simplesms::ussd::{decode_payload, interpret, Reply, ACTION_REQUIRED, NO_ACTION};
use windows::core::{Interface, IUnknown, HSTRING};
use windows::Networking::NetworkOperators::{MobileBroadbandAccount, UssdMessage, UssdReply, UssdSession};
use windows::Win32::NetworkManagement::MobileBroadband::{IMbnInterface, IMbnInterfaceManager, MbnInterfaceManager};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED};
use windows::Win32::System::Ole::{SafeArrayDestroy, SafeArrayGetElement, SafeArrayGetLBound, SafeArrayGetUBound};

/// Errors Windows gives when it cannot set up a session at all. The code has not reached
/// the network, so it is safe to try it another way.
const NOT_SET_UP: [u32; 3] = [0x8007_0032, 0x8007_029A, 0x8007_00AA];

/// How long to wait for the network, and then for the user to answer a menu.
const NETWORK_WAIT: Duration = Duration::from_secs(60);
const ANSWER_WAIT: Duration = Duration::from_secs(120);

pub enum Command {
    Answer(String),
    Cancel,
}

pub enum Outcome {
    Reply(Reply),
    Failed(String),
    /// A menu was left unanswered for too long.
    Expired,
}

enum Message {
    Command(Command),
    Network(Result<(i32, String), (u32, String)>),
}

pub struct Handle(Sender<Message>);

impl Handle {
    /// A conversation that has already ended ignores this.
    pub fn send(&self, command: Command) {
        let _ = self.0.send(Message::Command(command));
    }
}

fn describe(e: windows::core::Error) -> String {
    format!("{} (0x{:08X})", e.message(), e.code().0)
}

fn read(reply: &UssdReply) -> windows::core::Result<(i32, String)> {
    let code = reply.ResultCode()?.0;
    let message = reply.Message()?;
    let mut text = message.PayloadAsText().map(|t| t.to_string_lossy()).unwrap_or_default();
    if text.trim().is_empty() {
        if let Ok(bytes) = message.GetPayload() {
            text = decode_payload(message.DataCodingScheme().unwrap_or(0), &bytes);
        }
    }
    Ok((code, text))
}

/// The modem's interface ids, as the Mobile Broadband API lists them.
fn interfaces() -> windows::core::Result<Vec<String>> {
    let mut ids = Vec::new();
    unsafe {
        let manager: IMbnInterfaceManager = CoCreateInstance(&MbnInterfaceManager, None, CLSCTX_ALL)?;
        let array = manager.GetInterfaces()?;
        let read = (|| {
            for index in SafeArrayGetLBound(array, 1)?..=SafeArrayGetUBound(array, 1)? {
                let mut item: Option<IUnknown> = None;
                SafeArrayGetElement(array, &index, (&mut item as *mut Option<IUnknown>).cast())?;
                if let Some(item) = item {
                    ids.push(item.cast::<IMbnInterface>()?.InterfaceID()?.to_string());
                }
            }
            windows::core::Result::Ok(())
        })();
        let _ = SafeArrayDestroy(array);
        read?;
    }
    Ok(ids)
}

enum Route {
    Interface(String),
    Account(HSTRING),
}

impl Route {
    fn name(&self) -> &'static str {
        match self {
            Route::Interface(_) => "modem interface",
            Route::Account(_) => "broadband account",
        }
    }

    fn open(&self) -> windows::core::Result<UssdSession> {
        match self {
            Route::Interface(id) => UssdSession::CreateFromNetworkInterfaceId(&HSTRING::from(id.as_str())),
            Route::Account(id) => UssdSession::CreateFromNetworkAccountId(id),
        }
    }
}

fn routes() -> Vec<Route> {
    let mut routes: Vec<Route> = interfaces().unwrap_or_default().into_iter().map(Route::Interface).collect();
    if let Ok(accounts) = MobileBroadbandAccount::AvailableNetworkAccountIds() {
        routes.extend(accounts.into_iter().map(Route::Account));
    }
    routes
}

/// Stand-in network for demo mode, so the screens can be tried without a modem.
fn pretend(text: &str) -> (i32, String) {
    match text {
        "*101#" => (NO_ACTION, "Demo reply: your balance is 12.40. Nothing was sent.".into()),
        "1" => (NO_ACTION, "Demo reply: your balance is 12.40. Nothing was sent.".into()),
        "2" => (NO_ACTION, "Demo reply: 3 GB of data left. Nothing was sent.".into()),
        _ => (ACTION_REQUIRED, "Demo menu (nothing was sent)\n1. Balance\n2. Data left".into()),
    }
}

/// Sends `code` and reports every reply until the conversation is over. `report` also gets
/// true when no further reply will follow. Nothing is reported after a cancel.
pub fn start(code: String, demo: bool, report: impl Fn(Outcome, bool) + Send + 'static) -> Handle {
    let (sender, receiver) = channel();
    let network = sender.clone();
    std::thread::spawn(move || converse(code, demo, &receiver, &network, &report));
    Handle(sender)
}

fn converse(
    mut text: String,
    demo: bool,
    receiver: &Receiver<Message>,
    network: &Sender<Message>,
    report: &dyn Fn(Outcome, bool),
) {
    if !demo {
        // Needed for the Mobile Broadband API on this thread.
        unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); }
    }
    let mut untried = if demo { Vec::new() } else { routes() }.into_iter();
    // What each route that failed had to say.
    let mut failures: Vec<String> = Vec::new();
    let mut session: Option<(UssdSession, &'static str)> = None;
    let close = |session: &Option<(UssdSession, &'static str)>| {
        if let Some((session, _)) = session {
            let _ = session.Close();
        }
    };
    // Set once the network has answered; from then on the route is fixed.
    let mut connected = false;

    'ask: loop {
        if !demo && session.is_none() {
            let Some(route) = untried.next() else {
                let why = if failures.is_empty() {
                    "No mobile broadband modem or account is available.".to_string()
                } else {
                    failures.join("\n")
                };
                return report(Outcome::Failed(why), true);
            };
            match route.open() {
                Ok(opened) => session = Some((opened, route.name())),
                Err(e) => {
                    failures.push(format!("Opening by {}: {}", route.name(), describe(e)));
                    continue;
                }
            }
        }

        // Ask, without blocking this thread, so that Cancel is heard while waiting.
        let operation = match &session {
            None => {
                let _ = network.send(Message::Network(Ok(pretend(&text))));
                None
            }
            Some((open, name)) => {
                let sent = UssdMessage::CreateMessage(&HSTRING::from(text.as_str()))
                    .and_then(|request| open.SendMessageAndGetReplyAsync(&request))
                    .and_then(|operation| {
                        let network = network.clone();
                        operation.when(move |result| {
                            let reply = result.and_then(|r| read(&r)).map_err(|e| (e.code().0 as u32, describe(e)));
                            let _ = network.send(Message::Network(reply));
                        })?;
                        Ok(operation)
                    });
                match sent {
                    Ok(operation) => Some(operation),
                    Err(e) => {
                        let retry = !connected && NOT_SET_UP.contains(&(e.code().0 as u32));
                        failures.push(format!("Sending by {name}: {}", describe(e)));
                        close(&session);
                        if retry {
                            session = None;
                            continue;
                        }
                        return report(Outcome::Failed(failures.join("\n")), true);
                    }
                }
            }
        };

        let reply = loop {
            match receiver.recv_timeout(NETWORK_WAIT) {
                Ok(Message::Network(Ok((code, text)))) => break interpret(code, &text),
                Ok(Message::Network(Err((code, e)))) => {
                    failures.push(match &session {
                        Some((_, name)) => format!("Sending by {name}: {e}"),
                        None => e,
                    });
                    close(&session);
                    if !connected && NOT_SET_UP.contains(&code) {
                        session = None;
                        continue 'ask;
                    }
                    return report(Outcome::Failed(failures.join("\n")), true);
                }
                // An answer cannot be meant for a reply that has not arrived.
                Ok(Message::Command(Command::Answer(_))) => {}
                other => {
                    if let Some(operation) = &operation {
                        let _ = operation.Cancel();
                    }
                    close(&session);
                    if other.is_err() {
                        report(Outcome::Failed("The network did not answer in time. Try again.".into()), true);
                    }
                    return;
                }
            }
        };

        connected = true;
        let waiting = reply.expects_answer;
        report(Outcome::Reply(reply), !waiting);
        if !waiting {
            return close(&session);
        }
        text = match receiver.recv_timeout(ANSWER_WAIT) {
            Ok(Message::Command(Command::Answer(answer))) => answer,
            other => {
                close(&session);
                if other.is_err() {
                    report(Outcome::Expired, true);
                }
                return;
            }
        };
    }
}

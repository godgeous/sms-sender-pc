//! One USSD conversation, on a thread of its own so that menus can be answered.

use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;

use simplesms::ussd::{decode_payload, interpret, Reply, ACTION_REQUIRED, NO_ACTION};
use windows::core::HSTRING;
use windows::Networking::NetworkOperators::{MobileBroadbandAccount, UssdMessage, UssdReply, UssdSession};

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
    Network(Result<(i32, String), String>),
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

fn open() -> Result<UssdSession, String> {
    let accounts = MobileBroadbandAccount::AvailableNetworkAccountIds().map_err(describe)?;
    if accounts.Size().map_err(describe)? == 0 {
        return Err("No mobile broadband account is available.".into());
    }
    accounts.GetAt(0).and_then(|id| UssdSession::CreateFromNetworkAccountId(&id)).map_err(describe)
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
    let session = if demo {
        None
    } else {
        match open() {
            Ok(session) => Some(session),
            Err(e) => return report(Outcome::Failed(e), true),
        }
    };
    let close = || {
        if let Some(session) = &session {
            let _ = session.Close();
        }
    };

    loop {
        // Ask, without blocking this thread, so that Cancel is heard while waiting.
        let operation = match &session {
            None => {
                let _ = network.send(Message::Network(Ok(pretend(&text))));
                None
            }
            Some(session) => {
                let sent = UssdMessage::CreateMessage(&HSTRING::from(text.as_str()))
                    .and_then(|request| session.SendMessageAndGetReplyAsync(&request))
                    .and_then(|operation| {
                        let network = network.clone();
                        operation.when(move |result| {
                            let reply = result.and_then(|r| read(&r)).map_err(describe);
                            let _ = network.send(Message::Network(reply));
                        })?;
                        Ok(operation)
                    });
                match sent {
                    Ok(operation) => Some(operation),
                    Err(e) => {
                        close();
                        return report(Outcome::Failed(describe(e)), true);
                    }
                }
            }
        };

        let reply = loop {
            match receiver.recv_timeout(NETWORK_WAIT) {
                Ok(Message::Network(Ok((code, text)))) => break interpret(code, &text),
                Ok(Message::Network(Err(e))) => {
                    close();
                    return report(Outcome::Failed(e), true);
                }
                // An answer cannot be meant for a reply that has not arrived.
                Ok(Message::Command(Command::Answer(_))) => {}
                other => {
                    if let Some(operation) = &operation {
                        let _ = operation.Cancel();
                    }
                    close();
                    if other.is_err() {
                        report(Outcome::Failed("The network did not answer in time. Try again.".into()), true);
                    }
                    return;
                }
            }
        };

        let waiting = reply.expects_answer;
        report(Outcome::Reply(reply), !waiting);
        if !waiting {
            return close();
        }
        text = match receiver.recv_timeout(ANSWER_WAIT) {
            Ok(Message::Command(Command::Answer(answer))) => answer,
            other => {
                close();
                if other.is_err() {
                    report(Outcome::Expired, true);
                }
                return;
            }
        };
    }
}

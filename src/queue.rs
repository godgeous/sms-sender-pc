//! Sends pending messages on its own thread, with backoff. The database is the queue, so
//! nothing is lost on restart.

use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::model::{now, Message, Status, Time};
use crate::repo::{Repo, Result};
use crate::send::SendResult;

pub type SharedRepo = Arc<Mutex<Repo>>;

pub fn lock(repo: &SharedRepo) -> MutexGuard<'_, Repo> {
    // A panic elsewhere leaves the database itself consistent, so keep going.
    repo.lock().unwrap_or_else(|p| p.into_inner())
}

#[derive(Clone, Copy)]
pub struct Timing {
    pub max_retries: i64,
    pub base_delay: Duration,
    pub not_ready_delay: Duration,
    pub max_not_ready: Duration,
    /// A scheduled message later than this is held for the user to decide.
    pub late_limit: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            max_retries: 5,
            base_delay: Duration::from_secs(5),
            not_ready_delay: Duration::from_secs(15),
            max_not_ready: Duration::from_secs(30 * 60),
            late_limit: Duration::from_secs(10 * 60),
        }
    }
}

enum Signal {
    Wake,
    Stop,
}

pub struct Queue {
    repo: SharedRepo,
    signal: SyncSender<Signal>,
    worker: Option<JoinHandle<()>>,
}

impl Queue {
    /// `changed` runs after any message changes state.
    pub fn start(
        repo: SharedRepo,
        timing: Timing,
        send: impl FnMut(&Message) -> SendResult + Send + 'static,
        changed: impl Fn() + Send + 'static,
    ) -> Result<Self> {
        lock(&repo).requeue_interrupted()?;
        // One slot: a wake raised while the worker is busy is kept, further ones are redundant.
        let (signal, receiver) = sync_channel(1);
        let shared = repo.clone();
        let worker = std::thread::spawn(move || run(shared, timing, send, changed, receiver));
        Ok(Self { repo, signal, worker: Some(worker) })
    }

    pub fn enqueue(&self, to: &str, body: &str) -> Result<i64> {
        let id = lock(&self.repo).insert(&Message::outgoing(to, body))?;
        self.wake();
        Ok(id)
    }

    /// Holds the message until `at`.
    pub fn enqueue_at(&self, to: &str, body: &str, at: Time) -> Result<i64> {
        let message = Message { scheduled_at: Some(at), next_attempt_at: Some(at), ..Message::outgoing(to, body) };
        let id = lock(&self.repo).insert(&message)?;
        self.wake();
        Ok(id)
    }

    pub fn retry_failed(&self, id: i64) -> Result<bool> {
        let retried = lock(&self.repo).retry_failed(id)?;
        if retried {
            self.wake();
        }
        Ok(retried)
    }

    pub fn wake(&self) {
        if let Err(TrySendError::Disconnected(_)) = self.signal.try_send(Signal::Wake) {
            // The worker has stopped; the row waits in the database for the next start.
        }
    }
}

impl Drop for Queue {
    fn drop(&mut self) {
        let _ = self.signal.send(Signal::Stop);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn run(
    repo: SharedRepo,
    timing: Timing,
    mut send: impl FnMut(&Message) -> SendResult,
    changed: impl Fn(),
    receiver: Receiver<Signal>,
) {
    loop {
        let due = lock(&repo).due(20);
        let wait = match due {
            Ok(messages) if !messages.is_empty() => {
                let mut failed = false;
                for message in messages {
                    if matches!(receiver.try_recv(), Ok(Signal::Stop)) {
                        return;
                    }
                    failed |= attempt(&repo, &timing, &mut send, &changed, message).is_err();
                }
                if !failed {
                    continue;
                }
                Some(Duration::from_secs(5))
            }
            Ok(_) => match lock(&repo).earliest_pending() {
                Ok(None) => None,
                // The extra millisecond stops a fraction of one being truncated to no wait.
                Ok(Some(next)) => Some(
                    next.and_then(|t| (t - now()).to_std().ok())
                        .map_or(Duration::from_secs(1), |d| d + Duration::from_millis(1))
                        // Timers do not count time asleep, so look at the clock often.
                        .min(Duration::from_secs(30)),
                ),
                Err(_) => Some(Duration::from_secs(5)),
            },
            Err(_) => Some(Duration::from_secs(5)),
        };

        let signal = match wait {
            Some(time) => receiver.recv_timeout(time),
            None => receiver.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        if matches!(signal, Ok(Signal::Stop) | Err(RecvTimeoutError::Disconnected)) {
            return;
        }
    }
}

fn attempt(
    repo: &SharedRepo,
    timing: &Timing,
    send: &mut impl FnMut(&Message) -> SendResult,
    changed: &impl Fn(),
    mut m: Message,
) -> Result<()> {
    {
        // Claimed under one lock, so a message cancelled meanwhile is never sent.
        let repo = lock(repo);
        if !repo.by_id(m.id)?.is_some_and(|row| row.status == Status::Pending) {
            return Ok(());
        }
        let late = m.scheduled_at.and_then(|at| (now() - at).to_std().ok());
        if late.is_some_and(|late| late > timing.late_limit) {
            m.status = Status::Failed;
            m.error = "Not sent: its scheduled time was missed. Press Retry to send it now.".into();
            m.next_attempt_at = None;
            repo.update_delivery(&m)?;
            drop(repo);
            changed();
            return Ok(());
        }
        m.status = Status::Sending;
        repo.update_delivery(&m)?;
    }
    changed();

    // The lock is not held here: the modem can take many seconds.
    let result = send(&m);

    match result {
        SendResult::Sent => {
            m.status = Status::Sent;
            m.sent_at = Some(now());
            m.error.clear();
            m.next_attempt_at = None;
        }
        SendResult::NotReady(reason) => {
            let waited = (now() - m.scheduled_at.unwrap_or(m.created_at)).to_std().unwrap_or_default();
            if waited > timing.max_not_ready {
                m.status = Status::Failed;
                m.error = format!(
                    "Modem never became ready within {} minutes. {reason}",
                    timing.max_not_ready.as_secs() / 60
                );
                m.next_attempt_at = None;
            } else {
                m.status = Status::Pending;
                m.error = reason;
                m.next_attempt_at = Some(now() + timing.not_ready_delay);
            }
        }
        SendResult::Transient(error) => {
            m.retry_count += 1;
            m.error = error;
            if m.retry_count > timing.max_retries {
                m.status = Status::Failed;
                m.next_attempt_at = None;
            } else {
                m.status = Status::Pending;
                let factor = 1u32 << (m.retry_count - 1).clamp(0, 16);
                m.next_attempt_at = Some(now() + timing.base_delay * factor);
            }
        }
        SendResult::Permanent(error) => {
            m.retry_count += 1;
            m.status = Status::Failed;
            m.error = error;
            m.next_attempt_at = None;
        }
    }
    lock(repo).update_delivery(&m)?;
    changed();
    Ok(())
}

//! Keeps the panel fed from a thread of its own.
//!
//! The firmware falls back to its logo after ~2-3 s without a frame, so the
//! latest frame is resent every second whatever the frame loop is doing: a
//! slow sensor (NVML after resume), a theme reload running fontconfig, a big
//! usage reload. This thread also owns the connection: it reconnects when the
//! cooler is unplugged, a write fails, or the machine wakes from suspend.

use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use crate::clock::Stamp;
use crate::device::Panel;
use crate::log::Log;

/// The longest the panel goes without a frame.
const KEEPALIVE: Duration = Duration::from_secs(1);
const RETRY: Duration = Duration::from_secs(3);
/// Boot time running this far ahead of the monotonic clock means we slept;
/// the USB handle may be stale, so reconnect.
const WAKE_GAP: Duration = Duration::from_secs(5);

/// An overlay's first successfully transmitted frame, shared across all
/// its redraws so replacing an unsent frame cannot lose its acknowledgement.
#[derive(Clone, Default)]
pub struct Receipt(Arc<Mutex<Delivery>>);

#[derive(Default)]
struct Delivery {
    sent_at: Option<Instant>,
    reply: Option<mpsc::Sender<Result<String, String>>>,
    sending: bool,
    dismissed: bool,
}

impl Delivery {
    fn notify(&mut self) {
        let result = if self.sent_at.is_some() {
            Ok(String::new())
        } else if self.dismissed && !self.sending {
            Err("content replaced or dismissed before it was shown".into())
        } else {
            return;
        };
        if let Some(reply) = self.reply.take() {
            let _ = reply.send(result);
        }
    }
}

impl Receipt {
    pub fn sent_at(&self) -> Option<Instant> {
        self.0.lock().unwrap().sent_at
    }

    /// Registered before the overlay's first publish.
    pub fn wait(&self, reply: mpsc::Sender<Result<String, String>>) {
        self.0.lock().unwrap().reply = Some(reply);
    }

    pub fn dismiss(&self) {
        let mut d = self.0.lock().unwrap();
        d.dismissed = true;
        d.notify();
    }

    /// One sender. Claim the write before releasing the lock so dismissal
    /// either cancels it or leaves the answer to the USB completion.
    fn begin(&self) -> bool {
        let mut d = self.0.lock().unwrap();
        if d.dismissed {
            return false;
        }
        d.sending = true;
        true
    }

    fn finish(&self, sent: bool) {
        let mut d = self.0.lock().unwrap();
        d.sending = false;
        if sent {
            d.sent_at.get_or_insert_with(Instant::now);
        }
        d.notify();
    }

    #[cfg(test)]
    pub fn mark_sent(&self) {
        self.finish(true);
    }
}

#[derive(Clone)]
struct Frame {
    bytes: Arc<[u8]>,
    receipt: Option<Receipt>,
}

#[derive(Default)]
struct Slot {
    /// The latest frame (header + JPEG).
    frame: Option<Frame>,
    /// Last successful USB write on this connection, for snapshots.
    delivered: Option<Arc<[u8]>>,
    /// Published since the sender last picked it up.
    fresh: bool,
    connected: bool,
    generation: u64,
}

type Shared = Arc<(Mutex<Slot>, Condvar)>;

#[derive(Clone, Default)]
pub struct Sender {
    shared: Shared,
}

impl Sender {
    pub fn spawn(&self) {
        let s = self.shared.clone();
        thread::spawn(move || run(&s));
    }

    pub fn delivered(&self) -> Option<Arc<[u8]>> {
        self.shared.0.lock().unwrap().delivered.clone()
    }

    /// Queues a frame only if the connection it was drawn for is still current.
    pub fn publish(&self, connection: u64, frame: &[u8], receipt: Option<Receipt>) -> bool {
        let (slot, wake) = &*self.shared;
        let mut slot = slot.lock().unwrap();
        if !slot.connected || slot.generation != connection {
            return false;
        }
        slot.frame = Some(Frame {
            bytes: frame.into(),
            receipt,
        });
        slot.fresh = true;
        wake.notify_one();
        true
    }

    /// A new generation on every connection, including outages between ticks.
    pub fn connection(&self) -> Option<u64> {
        let slot = self.shared.0.lock().unwrap();
        slot.connected.then_some(slot.generation)
    }
}

fn run(shared: &Shared) {
    let mut log = Log::default();
    loop {
        let pause = connect(shared, &mut log, || {
            let mut panel = Panel::open()?;
            Ok((panel.pm, move |bytes: &[u8]| panel.send(bytes)))
        });
        thread::sleep(pause);
    }
}

/// Opens the panel and keeps it fed until the connection has to be made
/// again. Returns how long to wait before that: a failure is retried at
/// most once per `RETRY`, whether it was opening the panel that failed or
/// one that opens but won't take frames.
fn connect<S: FnMut(&[u8]) -> anyhow::Result<()>>(
    shared: &Shared,
    log: &mut Log,
    open: impl FnOnce() -> anyhow::Result<(u8, S)>,
) -> Duration {
    let started = Instant::now();
    let (pm, mut send) = match open() {
        Ok(panel) => panel,
        Err(e) => {
            log.error(format!("{e:#}"));
            return RETRY;
        }
    };
    set_connected(shared, true);

    let mut announced = false;
    let mut clocks = (Stamp::now(), Instant::now());
    let pause = loop {
        let frame = next_frame(shared);

        let now = (Stamp::now(), Instant::now());
        let boot = now.0 - clocks.0;
        if boot.saturating_sub(now.1 - clocks.1) > WAKE_GAP {
            log.info("woke from sleep; reconnecting".into());
            break Duration::ZERO;
        }
        clocks = now;

        let Some(frame) = frame else { continue };
        if let Err(e) = transmit(shared, frame, &mut send) {
            log.error(format!("{e:#}; reconnecting"));
            break RETRY.saturating_sub(started.elapsed());
        }
        // Only once it takes a frame, so one that opens but never does
        // logs its error once rather than on every try.
        if !std::mem::replace(&mut announced, true) {
            log.info(format!("connected to screen (PM={pm})"));
        }
    };
    set_connected(shared, false);
    pause
}

fn transmit(
    shared: &Shared,
    mut frame: Frame,
    send: impl FnOnce(&[u8]) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    if frame.receipt.as_ref().is_some_and(|r| !r.begin()) {
        // Keep the panel alive if rendering the replacement stalls. Only
        // repeat bytes confirmed on this connection, never a canceled frame.
        let Some(bytes) = shared.0.lock().unwrap().delivered.clone() else {
            return Ok(());
        };
        frame = Frame {
            bytes,
            receipt: None,
        };
    }
    let result = send(&frame.bytes);
    // Publish the snapshot before waking a waiting client.
    shared.0.lock().unwrap().delivered = result.is_ok().then_some(frame.bytes);
    if let Some(receipt) = frame.receipt {
        receipt.finish(result.is_ok());
    }
    result
}

/// Waits for a newly published frame, or `KEEPALIVE` at most, and returns
/// the latest frame either way.
fn next_frame(shared: &Shared) -> Option<Frame> {
    let (slot, wake) = &**shared;
    let mut slot = slot.lock().unwrap();
    if !slot.fresh {
        slot = wake.wait_timeout(slot, KEEPALIVE).unwrap().0;
    }
    slot.fresh = false;
    slot.frame.clone()
}

fn set_connected(shared: &Shared, connected: bool) {
    let mut slot = shared.0.lock().unwrap();
    slot.connected = connected;
    slot.frame = None;
    slot.delivered = None;
    slot.fresh = false;
    if connected {
        slot.generation += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dismissal_during_usb_waits_for_the_write_and_snapshots_follow_delivery() {
        for succeeds in [false, true] {
            let sender = Sender::default();
            set_connected(&sender.shared, true);
            let connection = sender.connection().unwrap();
            assert!(sender.publish(connection, b"old", None));
            let frame = next_frame(&sender.shared).unwrap();
            assert!(sender.delivered().is_none());
            transmit(&sender.shared, frame, |_| Ok(())).unwrap();

            let receipt = Receipt::default();
            let (tx, rx) = mpsc::channel();
            receipt.wait(tx);
            assert!(sender.publish(connection, b"new", Some(receipt.clone())));
            let frame = next_frame(&sender.shared).unwrap();
            let result = transmit(&sender.shared, frame.clone(), |_| {
                receipt.dismiss();
                assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
                assert_eq!(&*sender.delivered().unwrap(), b"old");
                anyhow::ensure!(succeeds, "USB failed");
                Ok(())
            });
            assert_eq!(result.is_ok(), succeeds);
            assert_eq!(rx.try_recv().unwrap().is_ok(), succeeds);
            assert_eq!(
                sender.delivered().as_deref(),
                succeeds.then_some(b"new".as_slice())
            );
            transmit(&sender.shared, frame, |bytes| {
                assert!(succeeds);
                assert_eq!(bytes, b"new");
                Ok(())
            })
            .unwrap();
            set_connected(&sender.shared, false);
            assert!(sender.delivered().is_none());
        }
    }

    #[test]
    fn latest_redraw_keeps_the_same_delivery_receipt() {
        let sender = Sender {
            shared: Shared::default(),
        };
        set_connected(&sender.shared, true);
        let connection = sender.connection().unwrap();
        let receipt = Receipt::default();
        assert!(sender.publish(connection, b"first", Some(receipt.clone())));
        assert!(sender.publish(connection, b"redrawn", Some(receipt.clone())));
        let frame = next_frame(&sender.shared).unwrap();
        assert_eq!(frame.bytes.as_ref(), b"redrawn");
        assert!(
            receipt.sent_at().is_none(),
            "publishing and selecting aren't delivery"
        );
        frame.receipt.as_ref().unwrap().mark_sent();
        let first = receipt.sent_at().unwrap();
        frame.receipt.as_ref().unwrap().mark_sent();
        assert_eq!(
            receipt.sent_at(),
            Some(first),
            "keepalive must not restart the lifetime"
        );

        set_connected(&sender.shared, false);
        set_connected(&sender.shared, true);
        assert!(sender.publish(
            sender.connection().unwrap(),
            b"still active",
            Some(receipt.clone())
        ));
        next_frame(&sender.shared)
            .unwrap()
            .receipt
            .as_ref()
            .unwrap()
            .mark_sent();
        assert_eq!(
            receipt.sent_at(),
            Some(first),
            "reconnect isn't a new lifetime"
        );
    }

    #[test]
    fn reconnect_discards_queued_content_and_rejects_in_flight_redraws() {
        let sender = Sender {
            shared: Shared::default(),
        };
        let dismissed = Receipt::default();
        assert!(sender.connection().is_none());
        assert!(!sender.publish(0, b"offline", Some(dismissed.clone())));

        set_connected(&sender.shared, true);
        let old_connection = sender.connection().unwrap();
        assert!(sender.publish(old_connection, b"dismissed", Some(dismissed.clone())));
        set_connected(&sender.shared, false);
        assert!(sender.connection().is_none());
        {
            let slot = sender.shared.0.lock().unwrap();
            assert!(slot.frame.is_none());
            assert!(!slot.fresh);
        }
        assert!(!sender.publish(old_connection, b"offline", Some(dismissed.clone())));

        // Reconnect before the frame loop observes the outage.
        set_connected(&sender.shared, true);
        let connection = sender.connection().unwrap();
        assert_ne!(connection, old_connection);
        assert!(next_frame(&sender.shared).is_none(), "nothing to replay");
        assert!(!sender.publish(old_connection, b"old render", Some(dismissed.clone())));
        assert!(sender.publish(connection, b"current", None));
        assert!(!sender.publish(old_connection, b"late render", Some(dismissed.clone())));
        assert_eq!(
            next_frame(&sender.shared).unwrap().bytes.as_ref(),
            b"current"
        );
        assert_eq!(
            next_frame(&sender.shared).unwrap().bytes.as_ref(),
            b"current",
            "keepalive"
        );
        assert!(dismissed.sent_at().is_none());
    }

    #[test]
    fn a_panel_that_wont_take_frames_is_retried_at_the_same_pace_as_a_missing_one() {
        let sender = Sender::default();
        let mut log = Log::default();
        let missing = connect(&sender.shared, &mut log, || {
            Err::<(u8, fn(&[u8]) -> anyhow::Result<()>), _>(anyhow::anyhow!("not found"))
        });
        assert_eq!(missing, RETRY);

        // `accepted` frames go through before one fails.
        for accepted in [0, 2] {
            let frames = sender.clone();
            let publisher = thread::spawn(move || {
                let connection = loop {
                    match frames.connection() {
                        Some(connection) => break connection,
                        None => thread::sleep(Duration::from_millis(1)),
                    }
                };
                while frames.publish(connection, b"frame", None) {
                    thread::sleep(Duration::from_millis(1));
                }
            });
            let mut left = accepted;
            let pause = connect(&sender.shared, &mut log, || {
                Ok((4, move |_: &[u8]| {
                    anyhow::ensure!(left > 0, "stalled");
                    left -= 1;
                    Ok(())
                }))
            });
            publisher.join().unwrap();
            assert!(pause > RETRY / 2 && pause <= RETRY, "{pause:?}");
            assert!(sender.connection().is_none());
        }
    }
}

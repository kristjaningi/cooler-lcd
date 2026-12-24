//! Live aircraft around a point, from adsb.fi's open data API (aircraft
//! heard by community ADS-B receivers; no account or key). Free for
//! personal, non-commercial use with attribution, which the radar's HUD
//! and the README give. adsb.lol serves the same format but rate-limits by
//! load without saying how much is allowed, and kept cutting this off.
//!
//! Fetched on a background thread, and only while the radar has been on
//! screen recently, so a carousel that rarely shows it makes few requests.

use std::sync::{Arc, Mutex};
use std::thread::{self, Thread};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, ensure};
use serde::Deserialize;
use serde_json::Value;

use crate::clock::Stamp;

/// adsb.fi allows one request a second; positions are dead reckoned between
/// polls, so a slow rate still moves smoothly. This is the fastest we poll;
/// the pace slows if we get rate limited anyway.
const POLL: Duration = Duration::from_secs(10);
/// A 429 at the steady pace slows it by this much, up to `MAX_PACE`...
const PACE_STEP: Duration = Duration::from_secs(2);
const MAX_PACE: Duration = Duration::from_secs(60);
/// ...and each success speeds it up by this much, so it settles just under
/// the limit instead of bouncing off it every minute.
const PACE_RELAX: Duration = Duration::from_millis(100);
/// First wait after HTTP 429, doubling while it persists.
const RATE_LIMIT_BACKOFF: Duration = Duration::from_secs(30);
const MAX_BACKOFF: Duration = Duration::from_secs(5 * 60);
/// The longest `Retry-After` honored, so a garbled header can't park the
/// feed for days (or overflow the doubling above).
const MAX_RETRY_AFTER: Duration = Duration::from_secs(60 * 60);
/// Position reports older than this are dropped, and tracks expire once
/// their last report is this old.
pub const MAX_AGE: Duration = Duration::from_secs(120);
/// Ground speeds above this are bad data, not aircraft.
const MAX_GS: f32 = 2000.0;
/// Stop fetching once the radar has been off screen this long.
const IDLE: Duration = Duration::from_secs(20);

#[derive(Clone, Debug)]
pub struct Aircraft {
    /// ICAO 24-bit address, stable per airframe.
    pub hex: String,
    /// Callsign, else registration, else the hex address.
    pub ident: String,
    pub lat: f32,
    pub lon: f32,
    /// Barometric altitude in feet; `None` on the ground.
    pub alt: Option<i32>,
    /// Ground speed in knots.
    pub gs: Option<f32>,
    /// Track over ground, degrees true.
    pub track: Option<f32>,
    /// Climb (+) or descent (-) in feet per minute.
    pub vrate: Option<i32>,
    /// Squawking 7500, 7600 or 7700, or flagged as an emergency.
    pub emergency: bool,
    /// When the position was measured.
    pub fixed_at: Stamp,
}

#[derive(Default)]
pub struct State {
    /// The latest aircraft list and its sequence number, which increases
    /// with every successful fetch.
    pub aircraft: Vec<Aircraft>,
    pub seq: u64,
    pub error: Option<String>,
    /// When the last fetch succeeded.
    pub fetched_at: Option<Stamp>,
    /// Last time the radar was drawn; fetching pauses when this gets old.
    wanted_at: Option<Stamp>,
    /// The fetching thread, to wake when it's paused and wanted again.
    worker: Option<Thread>,
}

impl State {
    pub fn want(&mut self) {
        let paused = !self.wanted();
        self.wanted_at = Some(Stamp::now());
        if paused && let Some(worker) = &self.worker {
            worker.unpark();
        }
    }

    pub fn pause(&mut self) {
        self.wanted_at = None;
    }

    fn wanted(&self) -> bool {
        self.wanted_at.is_some_and(|t| t.elapsed() < IDLE)
    }
}

pub type Shared = Arc<Mutex<State>>;

pub fn spawn(lat: f32, lon: f32, radius_nm: u32) -> Shared {
    let shared = Shared::default();
    let url = format!("https://opendata.adsb.fi/api/v3/lat/{lat}/lon/{lon}/dist/{radius_nm}");
    let s = shared.clone();
    thread::spawn(move || run(&s, &url));
    shared
}

fn run(shared: &Shared, url: &str) {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(10)))
        .http_status_as_error(false)
        .user_agent(concat!("cooler-lcd/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    let mut pacing = Pacing::default();
    // Set under the lock that `want` takes, so a radar that comes up after
    // this is looked at wakes the thread, and one that came up before is
    // seen below.
    shared.lock().unwrap().worker = Some(thread::current());
    loop {
        // Sleep, without polling, while the radar isn't on screen.
        if !shared.lock().unwrap().wanted() {
            thread::park();
            continue;
        }
        let wait = match fetch(&agent, url) {
            Ok(aircraft) => {
                let mut s = shared.lock().unwrap();
                if s.error.take().is_some() {
                    eprintln!("radar: adsb.fi reachable again");
                }
                s.aircraft = aircraft;
                s.seq += 1;
                s.fetched_at = Some(Stamp::now());
                pacing.succeeded()
            }
            Err(e) => {
                let backoff = pacing.failed(&e);
                let msg = match e {
                    FetchError::RateLimited(_) => "adsb.fi: rate limited".to_string(),
                    FetchError::Other(e) => format!("{e:#}"),
                };
                let mut s = shared.lock().unwrap();
                if s.error.as_ref() != Some(&msg) {
                    eprintln!(
                        "radar: {msg}; retrying in {}s, then polling every {:.1}s",
                        backoff.as_secs(),
                        pacing.pace.as_secs_f32()
                    );
                }
                s.error = Some(msg);
                backoff
            }
        };
        thread::sleep(wait);
    }
}

/// How long to wait before the next poll.
struct Pacing {
    /// The steady interval between successful polls.
    pace: Duration,
    /// The wait while errors persist.
    backoff: Duration,
    /// Whether the last poll succeeded, so this one came at the steady pace.
    steady: bool,
}

impl Default for Pacing {
    fn default() -> Self {
        Self {
            pace: POLL,
            backoff: POLL,
            steady: true,
        }
    }
}

impl Pacing {
    fn succeeded(&mut self) -> Duration {
        self.pace = relax(self.pace);
        self.backoff = self.pace;
        self.steady = true;
        self.pace
    }

    fn failed(&mut self, error: &FetchError) -> Duration {
        self.backoff = match error {
            FetchError::RateLimited(retry_after) => {
                // Only a 429 at the steady pace says the pace is too fast.
                // More of them while backing off would leave it at its
                // slowest for hours after a long spell of them.
                if self.steady {
                    self.pace = slow_down(self.pace);
                }
                rate_limited(self.backoff, *retry_after)
            }
            FetchError::Other(_) => (self.backoff * 2).min(MAX_BACKOFF),
        };
        self.steady = false;
        self.backoff
    }
}

/// The wait after a 429. Our own backoff stops growing at `MAX_BACKOFF`,
/// but a longer wait the server asks for is honored.
fn rate_limited(backoff: Duration, retry_after: Option<Duration>) -> Duration {
    (backoff * 2)
        .max(RATE_LIMIT_BACKOFF)
        .min(MAX_BACKOFF)
        .max(retry_after.unwrap_or_default().min(MAX_RETRY_AFTER))
}

fn slow_down(pace: Duration) -> Duration {
    (pace + PACE_STEP).min(MAX_PACE)
}

fn relax(pace: Duration) -> Duration {
    pace.saturating_sub(PACE_RELAX).max(POLL)
}

enum FetchError {
    RateLimited(Option<Duration>),
    Other(anyhow::Error),
}

impl<E: Into<anyhow::Error>> From<E> for FetchError {
    fn from(e: E) -> Self {
        FetchError::Other(e.into())
    }
}

fn fetch(agent: &ureq::Agent, url: &str) -> Result<Vec<Aircraft>, FetchError> {
    let mut resp = agent.get(url).call().context("adsb.fi")?;
    match resp.status().as_u16() {
        200 => {}
        429 => {
            let retry_after = resp
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok()?.parse().ok())
                .map(Duration::from_secs);
            return Err(FetchError::RateLimited(retry_after));
        }
        status => return Err(anyhow!("adsb.fi: HTTP {status}").into()),
    }
    let body = resp.body_mut().read_to_string()?;
    Ok(parse(&body, Stamp::now())?)
}

#[derive(Deserialize)]
struct Response {
    /// Read one at a time, so an entry that doesn't parse costs only itself.
    #[serde(default)]
    ac: Vec<Value>,
}

#[derive(Deserialize)]
struct Entry {
    hex: String,
    #[serde(rename = "type", default)]
    kind: String,
    flight: Option<String>,
    r: Option<String>,
    lat: Option<f32>,
    lon: Option<f32>,
    alt_baro: Option<Value>,
    gs: Option<f32>,
    track: Option<f32>,
    baro_rate: Option<f32>,
    geom_rate: Option<f32>,
    squawk: Option<String>,
    emergency: Option<String>,
    seen_pos: Option<f32>,
}

fn parse(body: &str, now: Stamp) -> Result<Vec<Aircraft>> {
    let resp: Response = serde_json::from_str(body).context("parsing adsb.fi response")?;
    let listed = resp.ac.len();
    let entries: Vec<Entry> = resp
        .ac
        .into_iter()
        .filter_map(|e| serde_json::from_value(e).ok())
        .collect();
    // Not one readable is a changed format, not an empty sky.
    ensure!(
        listed == 0 || !entries.is_empty(),
        "none of adsb.fi's {listed} aircraft could be read"
    );
    Ok(entries
        .into_iter()
        // Fixed ground transmitters (towers, test beacons) are not traffic.
        .filter(|e| !e.kind.ends_with("_nt"))
        .filter_map(|e| {
            let ident = [e.flight.as_deref(), e.r.as_deref()]
                .into_iter()
                .flatten()
                .map(str::trim)
                .find(|s| !s.is_empty())
                .unwrap_or(&e.hex)
                .to_string();
            let alt = match &e.alt_baro {
                Some(Value::Number(n)) => n.as_f64().map(|a| a as i32),
                _ => None,
            };
            let squawk_emergency = matches!(e.squawk.as_deref(), Some("7500" | "7600" | "7700"));
            // Not "lifeguard" (a medical flight), "minfuel" or "reserved":
            // priority statuses in the same field, and no emergency.
            let flagged = matches!(
                e.emergency.as_deref(),
                Some("general" | "nordo" | "unlawful" | "downed")
            );
            let (lat, lon) = (e.lat?, e.lon?);
            if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
                return None;
            }
            let seen = e.seen_pos.filter(|s| s.is_finite()).unwrap_or(0.0).max(0.0);
            if seen > MAX_AGE.as_secs_f32() {
                return None;
            }
            let age = Duration::from_secs_f32(seen);
            Some(Aircraft {
                lat,
                lon,
                ident,
                alt,
                gs: e.gs.filter(|g| (0.0..=MAX_GS).contains(g)),
                track: e.track.filter(|t| t.is_finite()),
                vrate: e.baro_rate.or(e.geom_rate).map(|r| r.round() as i32),
                emergency: squawk_emergency || flagged,
                fixed_at: now.checked_sub(age).unwrap_or(now),
                hex: e.hex,
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn wanting_the_feed_wakes_its_thread() {
        let mut state = State {
            worker: Some(thread::current()),
            ..State::default()
        };
        state.want();
        // The wake-up is kept for the next park, which returns at once.
        let started = Instant::now();
        thread::park_timeout(Duration::from_secs(5));
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn pace_settles_between_limits() {
        assert_eq!(relax(POLL), POLL);
        assert_eq!(slow_down(POLL), POLL + PACE_STEP);
        assert_eq!(slow_down(MAX_PACE), MAX_PACE);
        // One 429 costs 20 successful polls before the pace is back to it.
        let mut pace = slow_down(POLL);
        for _ in 0..19 {
            pace = relax(pace);
        }
        assert!(pace > POLL);
        assert_eq!(relax(pace), POLL);
    }

    #[test]
    fn a_spell_of_rate_limiting_slows_the_pace_once() {
        let limited = FetchError::RateLimited(None);
        let mut pacing = Pacing::default();
        assert_eq!(pacing.failed(&limited), RATE_LIMIT_BACKOFF);
        for _ in 0..20 {
            pacing.failed(&limited);
        }
        assert_eq!(pacing.backoff, MAX_BACKOFF);
        assert_eq!(pacing.pace, POLL + PACE_STEP, "not once per 429");
        // Nor does a 429 after another error say anything about the pace.
        let mut pacing = Pacing::default();
        pacing.failed(&FetchError::Other(anyhow!("offline")));
        pacing.failed(&limited);
        assert_eq!(pacing.pace, POLL);
        // Back at the steady pace, the next spell slows it again.
        assert_eq!(pacing.succeeded(), POLL);
        pacing.failed(&limited);
        assert_eq!(pacing.succeeded(), POLL + PACE_STEP - PACE_RELAX);
        pacing.failed(&limited);
        assert_eq!(pacing.pace, POLL + PACE_STEP * 2 - PACE_RELAX);
    }

    #[test]
    fn rate_limit_backoff_doubles_to_its_cap_but_honors_retry_after() {
        let secs = Duration::from_secs;
        assert_eq!(rate_limited(POLL, None), RATE_LIMIT_BACKOFF);
        assert_eq!(rate_limited(secs(60), None), secs(120));
        assert_eq!(rate_limited(MAX_BACKOFF, None), MAX_BACKOFF);
        // A shorter Retry-After doesn't cut our own backoff short...
        assert_eq!(rate_limited(secs(60), Some(secs(5))), secs(120));
        // ...a longer one is waited out, past our cap...
        assert_eq!(rate_limited(MAX_BACKOFF, Some(secs(600))), secs(600));
        // ...up to an hour, and waiting that long can't overflow the next
        // doubling.
        let longest = rate_limited(POLL, Some(secs(u64::MAX)));
        assert_eq!(longest, MAX_RETRY_AFTER);
        assert_eq!(rate_limited(longest, None), MAX_BACKOFF);
    }

    #[test]
    fn tells_emergencies_from_priority_statuses() {
        let flagged = |status: &str| {
            let body = format!(
                r#"{{"ac":[{{"hex":"4cc516","lat":64.1,"lon":-21.9,"emergency":"{status}"}}]}}"#
            );
            parse(&body, Stamp::now()).unwrap()[0].emergency
        };
        for status in ["general", "nordo", "unlawful", "downed"] {
            assert!(flagged(status), "{status}");
        }
        for status in ["none", "lifeguard", "minfuel", "reserved"] {
            assert!(!flagged(status), "{status}");
        }
    }

    #[test]
    fn parses_readsb_json() {
        let body = r#"{"ac":[
            {"hex":"4cc516","type":"adsb_icao","flight":"ICE27Y  ","r":"TF-FXH",
             "alt_baro":1075,"gs":102.1,"track":357.75,"geom_rate":-576,
             "squawk":"2313","emergency":"none","lat":64.1002,"lon":-21.9322,"seen_pos":0.2},
            {"hex":"4cc088","type":"adsb_icao_nt","r":"TWR","alt_baro":"ground",
             "lat":63.977,"lon":-21.634},
            {"hex":"4cc2aa","type":"adsb_icao","alt_baro":"ground","squawk":"7700",
             "lat":63.985,"lon":-22.6},
            {"hex":"abcdef","type":"mlat"},
            {"hex":"bad001","type":"adsb_icao","lat":1e38,"lon":-22.0},
            {"hex":"bad002","type":"adsb_icao","lat":64.0,"lon":-22.0,"seen_pos":180},
            {"hex":"bad003","type":"adsb_icao","lat":64.0,"lon":-22.0,"gs":1e30,"track":90}
        ]}"#;
        let ac = parse(body, Stamp::now()).unwrap();
        // Out-of-range coordinates and expired positions are dropped; an
        // impossible speed is discarded but the position kept.
        assert_eq!(ac.len(), 3);
        assert_eq!((ac[2].hex.as_str(), ac[2].gs), ("bad003", None));
        assert_eq!((ac[0].ident.as_str(), ac[0].alt), ("ICE27Y", Some(1075)));
        assert_eq!(ac[0].vrate, Some(-576));
        assert!(!ac[0].emergency);
        assert_eq!((ac[1].ident.as_str(), ac[1].alt), ("4cc2aa", None));
        assert!(ac[1].emergency);
    }

    #[test]
    fn a_malformed_entry_costs_only_itself() {
        let good = r#"{"hex":"4cc516","lat":64.1,"lon":-21.9,"baro_rate":-64.5}"#;
        let bad = r#"{"lat":64.1,"lon":-21.9},{"hex":"4cc517","lat":"north","lon":-21.9},null"#;
        let ac = parse(&format!(r#"{{"ac":[{bad},{good}]}}"#), Stamp::now()).unwrap();
        assert_eq!(ac.len(), 1);
        assert_eq!((ac[0].hex.as_str(), ac[0].vrate), ("4cc516", Some(-65)));
        // An empty sky is fine; a list with nothing readable in it isn't.
        assert!(parse(r#"{"ac":[]}"#, Stamp::now()).unwrap().is_empty());
        assert!(parse(&format!(r#"{{"ac":[{bad}]}}"#), Stamp::now()).is_err());
    }
}

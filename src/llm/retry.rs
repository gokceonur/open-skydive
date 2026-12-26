//! Trying a model call again when it failed for a passing reason: the
//! server is busy or overloaded (429, 529), had a server error (500, 502,
//! 503, 504), or the connection dropped before the reply began.
//!
//! A call is tried again only if nothing of the reply arrived yet, so no
//! text is shown twice and no tool call runs twice.

use super::{ChatModel, Flow, Request, StreamEvent, Turn};
use anyhow::Result;
use std::fmt;
use std::time::Duration;

/// How many times a call is tried again before the error is shown.
pub const RETRIES: u32 = 3;
/// A server that asks to wait longer than this is not waited for.
const LONGEST_WAIT: Duration = Duration::from_secs(30);

/// A model server's answer other than success.
#[derive(Debug)]
pub struct HttpError {
    pub status: u16,
    /// From the `retry-after` (seconds) or `retry-after-ms` header.
    pub retry_after: Option<Duration>,
    pub message: String,
}

impl fmt::Display for HttpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for HttpError {}

/// One wait before trying again, for the caller to show.
#[derive(Debug, Clone, PartialEq)]
pub struct Retry {
    /// 1 for the first retry.
    pub attempt: u32,
    pub wait: Duration,
    /// Why, in a few words: "busy (429)", "not answering (the connection dropped)".
    pub reason: String,
}

impl Retry {
    /// "The model server is busy (429). Trying again in 2 s (1 of 3)."
    pub fn note(&self) -> String {
        format!(
            "The model server is {}. Trying again in {} s ({} of {RETRIES}).",
            self.reason,
            self.wait.as_secs_f32().ceil() as u64,
            self.attempt
        )
    }
}

/// Why the error is worth another try, or `None` if it is not.
fn reason(err: &anyhow::Error) -> Option<(String, Option<Duration>)> {
    for cause in err.chain() {
        if let Some(h) = cause.downcast_ref::<HttpError>() {
            let why = match h.status {
                429 => "busy (429)".to_string(),
                529 => "overloaded (529)".to_string(),
                500 | 502 | 503 | 504 => format!("having trouble ({})", h.status),
                _ => return None,
            };
            return Some((why, h.retry_after));
        }
        if let Some(r) = cause.downcast_ref::<reqwest::Error>() {
            // A timeout is not tried again: the wait was already long.
            if r.is_timeout() {
                return None;
            }
            if r.is_connect() || r.is_request() {
                return Some(("not answering (the connection dropped)".into(), None));
            }
        }
        if let Some(io) = cause.downcast_ref::<std::io::Error>() {
            use std::io::ErrorKind::*;
            if matches!(io.kind(), ConnectionReset | ConnectionAborted | BrokenPipe | UnexpectedEof) {
                return Some(("not answering (the connection dropped)".into(), None));
            }
        }
    }
    None
}

/// The wait before retry number `attempt` (1-based), or `None` to give up.
pub fn plan(err: &anyhow::Error, attempt: u32) -> Option<Retry> {
    if attempt > RETRIES {
        return None;
    }
    let (reason, asked) = reason(err)?;
    let wait = match asked {
        Some(w) if w > LONGEST_WAIT => return None,
        Some(w) => w,
        None => Duration::from_secs(1 << (attempt - 1)), // 1, 2, 4 s
    };
    Some(Retry { attempt, wait, reason })
}

/// Read the wait a server asks for from its response headers.
pub fn retry_after(headers: &reqwest::header::HeaderMap) -> Option<Duration> {
    let num = |name: &str| headers.get(name)?.to_str().ok()?.trim().parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0);
    num("retry-after-ms")
        .map(|ms| Duration::from_secs_f64(ms / 1000.0))
        .or_else(|| num("retry-after").map(Duration::from_secs_f64))
}

/// [`ChatModel::stream`], tried again on passing errors while nothing of the
/// reply has arrived. `wait` is called before each retry: it shows the note,
/// sleeps, and returns `false` if the user stopped, which ends the tries
/// with the last error.
pub fn stream(
    model: &dyn ChatModel,
    req: &Request<'_>,
    on_event: &mut dyn FnMut(StreamEvent<'_>) -> Flow,
    wait: &mut dyn FnMut(&Retry) -> bool,
) -> Result<Turn> {
    let mut attempt = 0;
    loop {
        let mut arrived = false;
        let result = model.stream(req, &mut |e| {
            arrived = true;
            on_event(e)
        });
        let err = match result {
            Ok(turn) => return Ok(turn),
            Err(e) => e,
        };
        attempt += 1;
        match plan(&err, attempt) {
            Some(r) if !arrived => {
                log::warn!("model call failed ({err:#}); {}", r.note());
                if !wait(&r) {
                    return Err(err);
                }
            }
            _ => return Err(err),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::Message;
    use parking_lot::Mutex;

    fn http(status: u16, retry_after: Option<Duration>) -> anyhow::Error {
        anyhow::Error::new(HttpError { status, retry_after, message: format!("model server returned {status}") })
    }

    #[test]
    fn busy_and_server_errors_are_tried_again_with_growing_waits() {
        for status in [429, 500, 502, 503, 504, 529] {
            let e = http(status, None);
            assert_eq!(plan(&e, 1).unwrap().wait, Duration::from_secs(1), "{status}");
            assert_eq!(plan(&e, 2).unwrap().wait, Duration::from_secs(2));
            assert_eq!(plan(&e, 3).unwrap().wait, Duration::from_secs(4));
            assert!(plan(&e, 4).is_none(), "gives up after {RETRIES}");
        }
    }

    #[test]
    fn mistakes_in_the_request_are_not_tried_again() {
        for status in [400, 401, 403, 404, 422] {
            assert!(plan(&http(status, None), 1).is_none(), "{status}");
        }
        assert!(plan(&anyhow::anyhow!("model error: tools are not supported"), 1).is_none());
    }

    #[test]
    fn the_server_s_wait_is_used_unless_it_is_too_long() {
        let r = plan(&http(429, Some(Duration::from_secs(7))), 1).unwrap();
        assert_eq!(r.wait, Duration::from_secs(7));
        assert_eq!(r.note(), "The model server is busy (429). Trying again in 7 s (1 of 3).");
        assert!(plan(&http(429, Some(Duration::from_secs(120))), 1).is_none());
    }

    #[test]
    fn a_dropped_connection_is_tried_again_and_found_under_context() {
        let io = std::io::Error::new(std::io::ErrorKind::ConnectionReset, "reset by peer");
        let e = anyhow::Error::new(io).context("reading the reply");
        assert_eq!(plan(&e, 1).unwrap().reason, "not answering (the connection dropped)");
    }

    #[test]
    fn reads_retry_after_headers() {
        use reqwest::header::{HeaderMap, HeaderValue};
        let mut h = HeaderMap::new();
        assert_eq!(retry_after(&h), None);
        h.insert("retry-after", HeaderValue::from_static("3"));
        assert_eq!(retry_after(&h), Some(Duration::from_secs(3)));
        h.insert("retry-after-ms", HeaderValue::from_static("1500"));
        assert_eq!(retry_after(&h), Some(Duration::from_millis(1500)), "milliseconds win");
        let mut h = HeaderMap::new();
        h.insert("retry-after", HeaderValue::from_static("Wed, 21 Oct 2026 07:28:00 GMT"));
        assert_eq!(retry_after(&h), None, "a date is not read; the usual waits apply");
    }

    /// Fails with the queued errors in turn (`true`: after part of a reply
    /// arrived), then succeeds.
    struct Flaky {
        errors: Mutex<Vec<(anyhow::Error, bool)>>,
        calls: Mutex<u32>,
    }

    impl ChatModel for Flaky {
        fn stream(&self, _: &Request<'_>, on_event: &mut dyn FnMut(StreamEvent<'_>) -> Flow) -> Result<Turn> {
            *self.calls.lock() += 1;
            let next = self.errors.lock().pop();
            match next {
                Some((e, partial)) => {
                    if partial {
                        on_event(StreamEvent::Text("Clicking"));
                    }
                    Err(e)
                }
                None => {
                    on_event(StreamEvent::Text("done"));
                    Ok(Turn { text: "done".into(), ..Default::default() })
                }
            }
        }
    }

    fn flaky(errors: Vec<(anyhow::Error, bool)>) -> Flaky {
        // Popped from the end: reversed so they come in the order given.
        Flaky { errors: Mutex::new(errors.into_iter().rev().collect()), calls: Mutex::new(0) }
    }

    fn run(m: &Flaky, wait: &mut dyn FnMut(&Retry) -> bool) -> Result<Turn> {
        let system = "system".to_string();
        let messages = vec![Message::user_text("hi")];
        let req = Request { system: &system, messages: &messages, tools: &[] };
        stream(m, &req, &mut |_| Flow::Continue, wait)
    }

    #[test]
    fn retries_until_it_works_and_reports_each_wait() {
        let m = flaky(vec![(http(529, None), false), (http(429, Some(Duration::ZERO)), false)]);
        let mut waits = Vec::new();
        let turn = run(&m, &mut |r| {
            waits.push((r.attempt, r.reason.clone()));
            true
        })
        .unwrap();
        assert_eq!(turn.text, "done");
        assert_eq!(*m.calls.lock(), 3);
        assert_eq!(waits, vec![(1, "overloaded (529)".to_string()), (2, "busy (429)".to_string())]);
    }

    #[test]
    fn never_retries_once_the_reply_has_begun() {
        let m = flaky(vec![(http(503, None), true)]);
        let err = run(&m, &mut |_| panic!("must not wait")).unwrap_err();
        assert!(err.to_string().contains("503"));
        assert_eq!(*m.calls.lock(), 1);
    }

    #[test]
    fn a_stop_during_the_wait_ends_the_tries() {
        let m = flaky(vec![(http(429, None), false)]);
        let err = run(&m, &mut |_| false).unwrap_err();
        assert!(err.to_string().contains("429"));
        assert_eq!(*m.calls.lock(), 1);
    }

    #[test]
    fn gives_up_after_the_last_retry() {
        let m = flaky((0..5).map(|_| (http(502, Some(Duration::ZERO)), false)).collect());
        let mut waits = 0;
        assert!(run(&m, &mut |_| {
            waits += 1;
            true
        })
        .is_err());
        assert_eq!(waits, RETRIES);
        assert_eq!(*m.calls.lock(), RETRIES + 1);
    }
}

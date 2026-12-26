//! Echo cancellation for a live call.
//!
//! In a live call the model's voice leaves the speakers and comes back in
//! through the microphone. This takes it out again, so that the microphone
//! carries the user and not the model. [`Intake`] is given what the
//! microphone heard and what the speakers were handed ([`Speaker`]). It
//! finds how far the first runs behind the second ([`find_delay`]) and
//! subtracts the model's voice with a filter that learns the way from the
//! speakers to the microphone ([`EchoPathFilter`]).
//!
//! The filter is linear: it removes what the speakers played and leaves the
//! user's own words as they are. What a small speaker distorts stays, a
//! good deal quieter. Everything runs at 16 kHz on the microphone's thread.
//!
//! The filter, the delay finder and the way [`Canceller`] follows the delay
//! are ported from Benson (<https://github.com/kenveroworks/benson>:
//! `EchoPathFilter.swift`, `EchoDelayFinder.swift`, `TalkOverListener.swift`),
//! MIT License, Copyright (c) 2026 Kenvero. Its notice is in
//! `THIRD-PARTY-NOTICES.md`.

use crate::realtime::Resampler;
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

/// The rate everything here runs at, and the rate of what [`Intake`] gives.
pub const RATE: u32 = 16_000;

// ---------------------------------------------------------------- FFT

/// A radix-2 FFT of one size, on separate real and imaginary parts.
struct Fft {
    n: usize,
    /// cos and sin of 2πk/n, for k below n/2.
    cos: Vec<f32>,
    sin: Vec<f32>,
    /// Where each position goes when the bits of its index are reversed.
    rev: Vec<u32>,
}

impl Fft {
    fn new(n: usize) -> Self {
        assert!(n.is_power_of_two() && n >= 2);
        let bits = n.trailing_zeros();
        let rev = (0..n as u32).map(|i| i.reverse_bits() >> (32 - bits)).collect();
        let angle = |k: usize| 2.0 * std::f64::consts::PI * k as f64 / n as f64;
        Self {
            n,
            cos: (0..n / 2).map(|k| angle(k).cos() as f32).collect(),
            sin: (0..n / 2).map(|k| angle(k).sin() as f32).collect(),
            rev,
        }
    }

    /// In place. The inverse leaves out the division by n.
    fn run(&self, re: &mut [f32], im: &mut [f32], inverse: bool) {
        let n = self.n;
        assert!(re.len() == n && im.len() == n);
        for (i, j) in self.rev.iter().enumerate() {
            let j = *j as usize;
            if i < j {
                re.swap(i, j);
                im.swap(i, j);
            }
        }
        let mut len = 2;
        while len <= n {
            let (half, step) = (len / 2, n / len);
            for start in (0..n).step_by(len) {
                for k in 0..half {
                    let c = self.cos[k * step];
                    let s = if inverse { self.sin[k * step] } else { -self.sin[k * step] };
                    let (a, b) = (start + k, start + k + half);
                    let tr = re[b] * c - im[b] * s;
                    let ti = re[b] * s + im[b] * c;
                    re[b] = re[a] - tr;
                    im[b] = im[a] - ti;
                    re[a] += tr;
                    im[a] += ti;
                }
            }
            len *= 2;
        }
    }
}

/// The filter's FFT: two blocks.
static NARROW: LazyLock<Fft> = LazyLock::new(|| Fft::new(SIZE));
/// The delay finder's FFT: two seconds, and as much room again.
static WIDE: LazyLock<Fft> = LazyLock::new(|| Fft::new(WIDE_SIZE));

// ---------------------------------------------------------------- the filter

/// One block of the filter: 16 ms.
pub const BLOCK: usize = 256;
const SIZE: usize = 2 * BLOCK;
const BINS: usize = BLOCK;
/// How many blocks of the past the path may reach into: 0.32 s, for a room
/// and what is left of the delay.
const PARTITIONS: usize = 20;
/// How fast the path may change. Closer to 1: steadier. Lower: quicker
/// after the volume or the lid moves.
const MEMORY: f32 = 0.997;

/// The lower half of a spectrum of [`SIZE`] samples. Its first bin (the
/// constant part) is always zero.
#[derive(Clone)]
struct Spectrum {
    re: [f32; BINS],
    im: [f32; BINS],
}

impl Spectrum {
    const ZERO: Self = Self { re: [0.0; BINS], im: [0.0; BINS] };

    fn power(&self) -> [f32; BINS] {
        let mut out = [0.0; BINS];
        for i in 1..BINS {
            out[i] = self.re[i] * self.re[i] + self.im[i] * self.im[i];
        }
        out
    }
}

fn forward(x: &[f32; SIZE]) -> Spectrum {
    let (mut re, mut im) = (*x, [0.0f32; SIZE]);
    NARROW.run(&mut re, &mut im, false);
    let mut s = Spectrum::ZERO;
    s.re[1..].copy_from_slice(&re[1..BINS]);
    s.im[1..].copy_from_slice(&im[1..BINS]);
    s
}

fn inverse(s: &Spectrum) -> [f32; SIZE] {
    let (mut re, mut im) = ([0.0f32; SIZE], [0.0f32; SIZE]);
    for k in 1..BINS {
        re[k] = s.re[k];
        im[k] = s.im[k];
        re[SIZE - k] = s.re[k];
        im[SIZE - k] = -s.im[k];
    }
    NARROW.run(&mut re, &mut im, true);
    for v in &mut re {
        *v /= SIZE as f32;
    }
    re
}

/// Takes what the speakers play out of what the microphone hears, by
/// learning the way from the speakers to the microphone (delay, volume,
/// room). A partitioned-block Kalman filter in the frequency domain: it
/// keeps learning while the user talks over the sound, and it knows how
/// unsure it is of each part of the path.
///
/// 16 kHz, in blocks of [`BLOCK`] samples.
pub struct EchoPathFilter {
    /// The spectra of what was played, the newest first.
    history: VecDeque<Spectrum>,
    /// The path, one part for each block of the past.
    weights: Vec<Spectrum>,
    /// How unsure each weight is: its variance.
    doubt: Vec<[f32; BINS]>,
    /// The power of what the echo does not account for: the room, the user.
    near_power: [f32; BINS],
    last_played: [f32; BLOCK],
    /// The levels of the first quarter second of sound set the scale of
    /// the path: a quiet speaker must not be taken for a loud one, or the
    /// filter starts by adding sound.
    started: bool,
    warm_blocks: u32,
    mic_level: [f32; BINS],
    played_level: [f32; BINS],
}

impl Default for EchoPathFilter {
    fn default() -> Self {
        Self::new()
    }
}

impl EchoPathFilter {
    pub fn new() -> Self {
        Self {
            history: std::iter::repeat_n(Spectrum::ZERO, PARTITIONS).collect(),
            weights: vec![Spectrum::ZERO; PARTITIONS],
            doubt: vec![[0.0; BINS]; PARTITIONS],
            near_power: [1e-6; BINS],
            last_played: [0.0; BLOCK],
            started: false,
            warm_blocks: 0,
            mic_level: [0.0; BINS],
            played_level: [0.0; BINS],
        }
    }

    /// One block of the microphone and of what was played: the microphone
    /// without the speakers.
    pub fn process(&mut self, mic: &[f32], played: &[f32]) -> [f32; BLOCK] {
        assert!(mic.len() == BLOCK && played.len() == BLOCK);
        let mut both = [0.0f32; SIZE];
        both[..BLOCK].copy_from_slice(&self.last_played);
        both[BLOCK..].copy_from_slice(played);
        self.history.pop_back();
        self.history.push_front(forward(&both));
        self.last_played.copy_from_slice(played);

        if !self.started {
            self.start(mic);
        }

        // The echo as the filter knows it.
        let mut estimate = Spectrum::ZERO;
        for (x, w) in self.history.iter().zip(&self.weights) {
            for i in 1..BINS {
                estimate.re[i] += x.re[i] * w.re[i] - x.im[i] * w.im[i];
                estimate.im[i] += x.re[i] * w.im[i] + x.im[i] * w.re[i];
            }
        }
        let echo = inverse(&estimate);
        let mut clean = [0.0f32; BLOCK];
        for i in 0..BLOCK {
            clean[i] = mic[i] - echo[BLOCK + i];
        }

        let mut padded = [0.0f32; SIZE];
        padded[BLOCK..].copy_from_slice(&clean);
        let error = forward(&padded);
        let error_power = error.power();

        // How much echo is still expected in there, from how unsure each
        // weight is.
        let mut missed = [0.0f32; BINS];
        for (x, d) in self.history.iter().zip(&self.doubt) {
            for i in 1..BINS {
                missed[i] += (x.re[i] * x.re[i] + x.im[i] * x.im[i]) * d[i];
            }
        }
        // Whatever the expected echo does not account for is the room and
        // the user: the filter learns less then.
        let mut gain = [0.0f32; BINS];
        for i in 1..BINS {
            self.near_power[i] = 0.8 * self.near_power[i] + 0.2 * error_power[i];
            gain[i] = 1.0 / (0.5 * missed[i] + self.near_power[i] + 1e-9);
        }
        let decay = MEMORY * MEMORY;
        for p in 0..PARTITIONS {
            let x = &self.history[p];
            let mut step = Spectrum::ZERO;
            for i in 1..BINS {
                let g = self.doubt[p][i] * gain[i];
                step.re[i] = g * (x.re[i] * error.re[i] + x.im[i] * error.im[i]);
                step.im[i] = g * (x.re[i] * error.im[i] - x.im[i] * error.re[i]);
            }
            // Only a response that starts in this partition and is over
            // within it.
            let mut time = inverse(&step);
            time[BLOCK..].fill(0.0);
            let kept = forward(&time);
            let (w, d) = (&mut self.weights[p], &mut self.doubt[p]);
            for i in 1..BINS {
                w.re[i] += kept.re[i];
                w.im[i] += kept.im[i];
                let xx = x.re[i] * x.re[i] + x.im[i] * x.im[i];
                let left = d[i] * (1.0 - 0.5 * d[i] * gain[i] * xx);
                d[i] = decay * left.max(0.0) + (1.0 - decay) * (w.re[i] * w.re[i] + w.im[i] * w.im[i]) + 1e-9;
            }
        }
        clean
    }

    /// Waits for a little sound to have been played, then sets how unsure
    /// the filter is of a path it knows nothing of.
    fn start(&mut self, mic: &[f32]) {
        let mut padded = [0.0f32; SIZE];
        padded[BLOCK..].copy_from_slice(mic);
        let heard = forward(&padded).power();
        let played = self.history[0].power();
        if played.iter().sum::<f32>() <= 1e-3 {
            return;
        }
        for i in 1..BINS {
            self.mic_level[i] += heard[i];
            self.played_level[i] += played[i];
        }
        self.warm_blocks += 1;
        if self.warm_blocks < 16 {
            return;
        }
        self.started = true;
        for i in 1..BINS {
            // Neighbouring bins together: one bin of a quarter second says
            // little.
            let (lo, hi) = (i.saturating_sub(6).max(1), (i + 6).min(BINS - 1));
            let heard: f32 = self.mic_level[lo..=hi].iter().sum();
            let played: f32 = self.played_level[lo..=hi].iter().sum();
            let ratio = heard / (played + 1e-9);
            for (p, d) in self.doubt.iter_mut().enumerate() {
                // Early parts of a room's response are the strong ones.
                d[i] = ratio * (0.35 * 0.7f32.powi(p as i32) + 0.001);
            }
        }
    }
}

// ---------------------------------------------------------------- the delay

/// The most samples the delay finder uses of each signal: two seconds.
const WINDOW: usize = 32_768;
const WIDE_SIZE: usize = 2 * WINDOW;

/// Where the microphone was found to run behind what was played.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Found {
    /// Samples at 16 kHz.
    pub lag: usize,
    /// The peak against the average of the rest. A chance peak stays below
    /// about 8.
    pub sharpness: f32,
}

/// How far the microphone runs behind what the speakers play: the
/// speaker's own latency (a quarter of a second and more over Bluetooth),
/// the air, and whatever the two streams' buffers add. By the phase of the
/// two signals, over a second or two of sound, so volume and room matter
/// little.
///
/// `mic` and `played` cover the same stretch of time. Looks for lags from 0
/// up to `max_lag`.
pub fn find_delay(mic: &[f32], played: &[f32], max_lag: usize) -> Option<Found> {
    if mic.len() < 8_000 || mic.len() != played.len() || max_lag == 0 || max_lag > WINDOW {
        return None;
    }
    let (mr, mi) = wide_spectrum(mic);
    let (pr, pi) = wide_spectrum(played);
    let (mut re, mut im) = (vec![0.0f32; WIDE_SIZE], vec![0.0f32; WIDE_SIZE]);
    // 200 Hz to 6 kHz: a laptop speaker plays little below, and there is
    // little speech above.
    let bin = |hz: usize| hz * WIDE_SIZE / RATE as usize;
    for i in bin(200)..bin(6_000) {
        let r = mr[i] * pr[i] + mi[i] * pi[i];
        let q = mi[i] * pr[i] - mr[i] * pi[i];
        // Mostly the phase, a little of the level.
        let w = (r * r + q * q).powf(0.4) + 1e-12;
        re[i] = r / w;
        im[i] = q / w;
        re[WIDE_SIZE - i] = re[i];
        im[WIDE_SIZE - i] = -im[i];
    }
    WIDE.run(&mut re, &mut im, true);
    let (mut top, mut at, mut sum) = (0.0f32, 0, 0.0f32);
    for (i, v) in re[..max_lag].iter().enumerate() {
        let size = v.abs();
        sum += size;
        if size > top {
            (top, at) = (size, i);
        }
    }
    let mean = sum / max_lag as f32;
    (mean > 0.0).then(|| Found { lag: at, sharpness: top / mean })
}

/// The spectrum of the last [`WINDOW`] samples of `x`, without its constant
/// part.
fn wide_spectrum(x: &[f32]) -> (Vec<f32>, Vec<f32>) {
    let tail = &x[x.len().saturating_sub(WINDOW)..];
    let (mut re, mut im) = (vec![0.0f32; WIDE_SIZE], vec![0.0f32; WIDE_SIZE]);
    re[..tail.len()].copy_from_slice(tail);
    WIDE.run(&mut re, &mut im, false);
    re[0] = 0.0;
    im[0] = 0.0;
    (re, im)
}

// ---------------------------------------------------------------- the canceller

/// The filter starts this much before the delay found, for the sound that
/// takes a shorter way.
const MARGIN: usize = 160;
/// A peak this sharp is the echo itself.
const SHARP_ENOUGH: f32 = 12.0;
/// The longest delay looked for: half a second.
const MAX_LAG: usize = 8_000;
/// How much of both signals is kept for finding the delay again.
const KEEP: usize = WINDOW + MAX_LAG;
/// A sample of the speakers' sound above this counts as sound.
const AUDIBLE: f32 = 1e-3;
/// Looks in a row without the echo after which it is taken to be gone.
const GONE_LOOKS: u32 = 5;
/// Blocks of the speakers' sound after which the canceller says in the log
/// how much it took out: ten seconds.
const REPORT_BLOCKS: u32 = 625;

/// Takes the speakers out of the microphone, given both for the same
/// stretch of time: finds how far the microphone runs behind, and runs
/// [`EchoPathFilter`] from there. Until the delay is known the microphone
/// passes as it is, so nothing waits. Fed samples alone, so the tests run
/// the very same code on made-up rooms.
pub struct Canceller {
    filter: EchoPathFilter,
    /// How far the microphone runs behind what was played. `None` until
    /// the echo was heard.
    lag: Option<usize>,
    /// The last of the microphone and of what was played, sample for sample.
    mic: Vec<f32>,
    played: Vec<f32>,
    /// How much of `mic` has been given out.
    done: usize,
    /// Samples since the delay was last looked for.
    since_look: usize,
    /// Looks that found no echo while the speakers played, one after the
    /// other.
    missed_looks: u32,
    /// A delay outside the filter's reach, seen once.
    other_lag: Option<usize>,
    /// The microphone's energy and what was left of it, over the blocks in
    /// which the speakers played, since the last line in the log.
    heard: f64,
    left: f64,
    loud_blocks: u32,
}

impl Default for Canceller {
    fn default() -> Self {
        Self::new()
    }
}

impl Canceller {
    pub fn new() -> Self {
        Self {
            filter: EchoPathFilter::new(),
            lag: None,
            mic: Vec::new(),
            played: Vec::new(),
            done: 0,
            since_look: 0,
            missed_looks: 0,
            other_lag: None,
            heard: 0.0,
            left: 0.0,
            loud_blocks: 0,
        }
    }

    /// The same stretch of the microphone and of what was played. Returns
    /// the microphone without the speakers: all of it while the delay is
    /// not known, whole blocks after that (the rest comes with the next
    /// call, see [`Self::rest`]).
    pub fn process(&mut self, mic: &[f32], played: &[f32]) -> Vec<f32> {
        assert_eq!(mic.len(), played.len());
        self.mic.extend_from_slice(mic);
        self.played.extend_from_slice(played);
        self.since_look += mic.len();
        // Often until the echo is heard, then once a second. With
        // headphones on there is none to find: once a second then, too.
        let every = if self.lag.is_none() && self.missed_looks < 12 { 4_000 } else { 16_000 };
        if self.since_look >= every && self.mic.len() >= 12_000 {
            self.since_look = 0;
            self.look();
        }
        let out = self.drain();
        let extra = self.done.min(self.mic.len().saturating_sub(KEEP));
        if extra > 0 {
            self.mic.drain(..extra);
            self.played.drain(..extra);
            self.done -= extra;
        }
        out
    }

    /// What the microphone heard that has not been given out yet, as it
    /// is: for when the canceller is put away.
    pub fn rest(&self) -> &[f32] {
        &self.mic[self.done..]
    }

    /// How far the microphone runs behind the speakers, in samples, once
    /// their echo was heard.
    #[cfg(test)]
    fn delay(&self) -> Option<usize> {
        self.lag.map(|lag| lag + MARGIN)
    }

    fn drain(&mut self) -> Vec<f32> {
        let Some(lag) = self.lag else {
            let out = self.mic[self.done..].to_vec();
            self.done = self.mic.len();
            return out;
        };
        let mut out = Vec::new();
        while self.done + BLOCK <= self.mic.len() {
            let played = self.piece(self.done, lag);
            let mic = &self.mic[self.done..self.done + BLOCK];
            let clean = self.filter.process(mic, &played);
            if played.iter().any(|s| s.abs() > AUDIBLE) {
                self.heard += mic.iter().map(|s| f64::from(s * s)).sum::<f64>();
                self.left += clean.iter().map(|s| f64::from(s * s)).sum::<f64>();
                self.loud_blocks += 1;
            }
            out.extend_from_slice(&clean);
            self.done += BLOCK;
        }
        if self.loud_blocks >= REPORT_BLOCKS {
            let down = 10.0 * (self.heard / self.left.max(1e-12)).log10();
            log::info!("echo: the microphone is {down:.0} dB quieter without the speakers (their last 10 s of sound)");
            (self.heard, self.left, self.loud_blocks) = (0.0, 0.0, 0);
        }
        out
    }

    /// What was played `lag` samples before the block of the microphone
    /// that starts at `start`.
    fn piece(&self, start: usize, lag: usize) -> [f32; BLOCK] {
        let mut out = [0.0; BLOCK];
        for (i, o) in out.iter_mut().enumerate() {
            if let Some(at) = (start + i).checked_sub(lag) {
                *o = self.played[at];
            }
        }
        out
    }

    fn look(&mut self) {
        let n = self.mic.len().min(WINDOW);
        let (mic, played) = (&self.mic[self.mic.len() - n..], &self.played[self.played.len() - n..]);
        // Without a quarter second of the speakers' sound in it there is
        // nothing to find.
        if played.iter().filter(|s| s.abs() > AUDIBLE).count() < 4_000 {
            return;
        }
        let found = find_delay(mic, played, MAX_LAG).filter(|f| f.sharpness >= SHARP_ENOUGH);
        let Some(found) = found else {
            self.missed_looks = self.missed_looks.saturating_add(1);
            // The speakers play and the microphone has not heard them for
            // five seconds: headphones went in, or the sound went off. A
            // filter with nothing to learn from only harms what the user says.
            if self.lag.is_some() && self.missed_looks >= GONE_LOOKS {
                log::info!("echo: the microphone no longer hears the speakers; passing it as it is");
                self.lag = None;
                self.other_lag = None;
            }
            return;
        };
        self.missed_looks = 0;
        let new = found.lag.saturating_sub(MARGIN);
        let Some(lag) = self.lag else {
            self.begin(new);
            return;
        };
        // Within the filter's reach it follows by itself. Outside it, twice
        // in a row: the output has changed.
        if new + MARGIN / 2 >= lag && new <= lag + 1_600 {
            self.other_lag = None;
        } else if self.other_lag.is_some_and(|other| other.abs_diff(new) < 160) {
            self.begin(new);
        } else {
            self.other_lag = Some(new);
        }
    }

    /// A new filter, taught by the sound already heard.
    fn begin(&mut self, new: usize) {
        log::info!(
            "echo: the microphone hears the speakers {} ms later; taking them out from here on",
            (new + MARGIN) * 1000 / RATE as usize
        );
        self.lag = Some(new);
        self.other_lag = None;
        self.missed_looks = 0;
        self.filter = EchoPathFilter::new();
        (self.heard, self.left, self.loud_blocks) = (0.0, 0.0, 0);
        // In blocks that end where the next one given out starts.
        let mut at = self.done % BLOCK;
        while at + BLOCK <= self.done {
            let played = self.piece(at, new);
            self.filter.process(&self.mic[at..at + BLOCK], &played);
            at += BLOCK;
        }
    }
}

// ---------------------------------------------------------------- the speakers

/// Without a sample handed to the device for this long, nothing is playing:
/// the output is closed or stuck.
const ALIVE: Duration = Duration::from_millis(300);

/// What the speakers of a live call are handed, sample by sample, kept for
/// the microphone's side to take. The audio callback writes it, so on that
/// side nothing here allocates.
#[derive(Clone)]
pub struct Speaker(Arc<Mutex<Handed>>);

struct Handed {
    /// Mono, at `rate`. The oldest go when nobody takes them.
    samples: VecDeque<f32>,
    rate: u32,
    limit: usize,
    /// When the device last asked for sound.
    at: Option<Instant>,
}

/// The audio callback's hold on a [`Speaker`], for one buffer.
pub struct Handing<'a>(parking_lot::MutexGuard<'a, Handed>);

impl Handing<'_> {
    /// One sample on its way to the device.
    pub fn push(&mut self, sample: f32) {
        let h = &mut *self.0;
        if h.samples.len() >= h.limit {
            h.samples.pop_front();
        }
        h.samples.push_back(sample);
    }
}

#[cfg(test)]
impl Handing<'_> {
    /// Everything kept, moved into `out`.
    pub fn drain_into(&mut self, out: &mut Vec<f32>) {
        out.extend(self.0.samples.drain(..));
    }
}

impl Drop for Handing<'_> {
    fn drop(&mut self) {
        self.0.at = Some(Instant::now());
    }
}

impl Speaker {
    /// For a device that plays at `rate`. Keeps two seconds when nobody
    /// takes them.
    pub fn new(rate: u32) -> Self {
        let limit = rate.max(8_000) as usize * 2;
        Self(Arc::new(Mutex::new(Handed { samples: VecDeque::with_capacity(limit), rate, limit, at: None })))
    }

    /// For the audio callback: everything it hands the device in this
    /// buffer goes through `push`, silence too.
    pub fn hand(&self) -> Handing<'_> {
        Handing(self.0.lock())
    }

    fn rate(&self) -> u32 {
        self.0.lock().rate
    }

    /// Everything handed to the device since the last call.
    fn take(&self) -> Vec<f32> {
        self.0.lock().samples.drain(..).collect()
    }

    /// The device is asking for sound.
    fn alive(&self) -> bool {
        self.0.lock().at.is_some_and(|t| t.elapsed() < ALIVE)
    }

    fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

// ---------------------------------------------------------------- the way in

/// The microphone may run this far ahead of what the speakers were handed
/// before the two are put side by side anew: 120 ms.
const MIC_AHEAD: usize = 1_920;
/// And the speakers this far ahead of the microphone: 250 ms.
const SPEAKER_AHEAD: usize = 4_000;

/// The microphone's way in while a live call may play on this computer's
/// speakers: what the microphone gave goes in at its own rate, and comes
/// out at [`RATE`] without the call's voice.
///
/// The two streams are put side by side by counting samples: from the
/// moment a [`Speaker`] is first seen, a sample of the microphone and a
/// sample handed to the speakers at about the same time stand next to
/// each other. How far the echo then runs behind is for [`Canceller`] to
/// find.
pub struct Intake {
    to_rate: Resampler,
    /// The speaker being followed, and its samples' way to [`RATE`].
    following: Option<(Speaker, Resampler)>,
    /// The microphone, waiting for what was played beside it.
    mic: VecDeque<f32>,
    /// What was played, waiting for the microphone beside it.
    played: VecDeque<f32>,
    canceller: Canceller,
}

impl Intake {
    pub fn new(mic_rate: u32) -> Self {
        Self {
            to_rate: Resampler::new(mic_rate, RATE),
            following: None,
            mic: VecDeque::new(),
            played: VecDeque::new(),
            canceller: Canceller::new(),
        }
    }

    /// `mic`: what the microphone gave since the last call. `speaker`: the
    /// live call's speaker, when its voice plays on this computer.
    pub fn take(&mut self, mic: &[f32], speaker: Option<&Speaker>) -> Vec<f32> {
        let mut out = Vec::new();
        let speaker = speaker.filter(|s| s.alive());
        let same = match (&self.following, speaker) {
            (Some((mine, _)), Some(theirs)) => mine.same(theirs),
            (None, None) => true,
            _ => false,
        };
        if !same {
            // Another output, or none: what was learned is of no use.
            self.restart(&mut out);
            if let Some(s) = speaker {
                // Side by side from here on: neither what it played before
                // nor what the microphone gave before stands beside anything.
                s.take();
                self.following = Some((s.clone(), Resampler::new(s.rate(), RATE)));
                out.extend(self.to_rate.process(mic));
                return out;
            }
            self.following = None;
        }
        self.mic.extend(self.to_rate.process(mic));
        let Some((speaker, to_rate)) = &mut self.following else {
            out.extend(self.mic.drain(..));
            return out;
        };
        self.played.extend(to_rate.process(&speaker.take()));
        let n = self.mic.len().min(self.played.len());
        let mic: Vec<f32> = self.mic.drain(..n).collect();
        let played: Vec<f32> = self.played.drain(..n).collect();
        out.extend(self.canceller.process(&mic, &played));
        if self.mic.len() > MIC_AHEAD || self.played.len() > SPEAKER_AHEAD {
            // One of the two stopped for a moment, or their clocks differ:
            // side by side again from here.
            log::debug!(
                "echo: microphone {} and speakers {} samples ahead, starting over",
                self.mic.len(),
                self.played.len()
            );
            self.restart(&mut out);
        }
        out
    }

    /// Gives out what waits, as the microphone heard it, and forgets the
    /// path.
    fn restart(&mut self, out: &mut Vec<f32>) {
        out.extend_from_slice(self.canceller.rest());
        out.extend(self.mic.drain(..));
        self.played.clear();
        self.canceller = Canceller::new();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Numbers that look random and are the same every time.
    struct Noise(u64);

    impl Noise {
        /// Between -1 and 1.
        fn next(&mut self) -> f32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 40) as f32 / (1u64 << 23) as f32 - 1.0
        }
    }

    /// Sound like a voice: noise in the band of speech, in syllables, with
    /// a pause now and then.
    fn voice(seed: u64, n: usize) -> Vec<f32> {
        let mut noise = Noise(seed);
        let (mut low, mut slow) = (0.0f32, 0.0f32);
        (0..n)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                // Out with the hiss and with the rumble.
                low += 0.35 * (noise.next() - low);
                slow += 0.01 * (low - slow);
                let syllable = (std::f32::consts::PI * 3.7 * t).sin().powi(2);
                let pause = if (t * 0.6).fract() > 0.8 { 0.0 } else { 1.0 };
                0.6 * (low - slow) * syllable * pause
            })
            .collect()
    }

    /// A small room: the sound straight from the speaker, and what comes
    /// back from the walls over the next 50 ms.
    fn room(seed: u64) -> Vec<f32> {
        let mut noise = Noise(seed);
        let mut h: Vec<f32> = (0..800).map(|i| 0.12 * noise.next() * (-(i as f32) / 160.0).exp()).collect();
        h[0] = 0.5;
        h
    }

    /// What the microphone hears of `played`: `delay` samples later,
    /// through the room.
    fn echo(played: &[f32], delay: usize, room: &[f32]) -> Vec<f32> {
        let mut out = vec![0.0f32; played.len()];
        for (i, o) in out.iter_mut().enumerate() {
            let Some(newest) = i.checked_sub(delay) else { continue };
            let reach = room.len().min(newest + 1);
            *o = (0..reach).map(|k| room[k] * played[newest - k]).sum();
        }
        out
    }

    fn energy(x: &[f32]) -> f64 {
        x.iter().map(|s| f64::from(s * s)).sum()
    }

    fn db(over: f64, under: f64) -> f64 {
        10.0 * (over / under.max(1e-20)).log10()
    }

    fn add(a: &[f32], b: &[f32]) -> Vec<f32> {
        a.iter().zip(b).map(|(x, y)| x + y).collect()
    }

    /// The canceller fed as the microphone's thread feeds it: 50 ms at a
    /// time.
    fn run(canceller: &mut Canceller, mic: &[f32], played: &[f32]) -> Vec<f32> {
        let mut out = Vec::new();
        for (m, p) in mic.chunks(800).zip(played.chunks(800)) {
            out.extend(canceller.process(m, p));
        }
        out
    }

    #[test]
    fn fft_gives_a_tone_its_bin_and_comes_back() {
        let fft = Fft::new(64);
        let tone: Vec<f32> = (0..64).map(|i| (2.0 * std::f32::consts::PI * 5.0 * i as f32 / 64.0).cos()).collect();
        let (mut re, mut im) = (tone.clone(), vec![0.0f32; 64]);
        fft.run(&mut re, &mut im, false);
        for k in 0..64 {
            let want = if k == 5 || k == 59 { 32.0 } else { 0.0 };
            assert!((re[k] - want).abs() < 1e-3 && im[k].abs() < 1e-3, "bin {k}: {} {}", re[k], im[k]);
        }
        fft.run(&mut re, &mut im, true);
        for (back, was) in re.iter().zip(&tone) {
            assert!((back / 64.0 - was).abs() < 1e-5);
        }
    }

    #[test]
    fn a_block_goes_to_its_spectrum_and_back() {
        let mut noise = Noise(7);
        let mut x = [0.0f32; SIZE];
        x.iter_mut().for_each(|v| *v = noise.next());
        // Without its constant part and its highest tone, which a spectrum
        // here does not carry.
        let mean = x.iter().sum::<f32>() / SIZE as f32;
        let top = x.iter().enumerate().map(|(i, v)| if i % 2 == 0 { *v } else { -*v }).sum::<f32>() / SIZE as f32;
        let back = inverse(&forward(&x));
        for (i, (b, v)) in back.iter().zip(&x).enumerate() {
            let carried = v - mean - if i % 2 == 0 { top } else { -top };
            assert!((b - carried).abs() < 1e-4, "{i}: {b} {carried}");
        }
    }

    #[test]
    fn the_delay_is_found_through_a_room_and_under_a_voice() {
        let played = voice(1, 32_000);
        let near = voice(2, 32_000);
        for delay in [0, 37, 700, 4_321, 7_900] {
            let heard = add(&echo(&played, delay, &room(3)), &near);
            let found = find_delay(&heard, &played, MAX_LAG).expect("something played");
            assert_eq!(found.lag, delay);
            assert!(found.sharpness > 2.0 * SHARP_ENOUGH, "{delay}: {}", found.sharpness);
        }
    }

    #[test]
    fn no_delay_is_found_where_there_is_no_echo() {
        let played = voice(1, 32_000);
        // Headphones: the microphone hears the user alone.
        let found = find_delay(&voice(2, 32_000), &played, MAX_LAG).expect("something played");
        assert!(found.sharpness < SHARP_ENOUGH, "{}", found.sharpness);
        // A microphone that hears nothing at all, and one too short to tell.
        assert_eq!(find_delay(&vec![0.0; 32_000], &played, MAX_LAG), None);
        assert_eq!(find_delay(&played[..4_000], &played[..4_000], MAX_LAG), None);
    }

    #[test]
    fn the_filter_learns_a_room_and_leaves_the_user_alone() {
        let n = 6 * RATE as usize;
        let played = voice(1, n);
        let echoed = echo(&played, 40, &room(3));
        // The user says something in the fifth second, over the speakers.
        let mut near = vec![0.0f32; n];
        let said = voice(2, RATE as usize);
        near[4 * RATE as usize..5 * RATE as usize].copy_from_slice(&said);
        let mic = add(&echoed, &near);

        let mut filter = EchoPathFilter::new();
        let mut clean = Vec::new();
        for (m, p) in mic.chunks(BLOCK).zip(played.chunks(BLOCK)) {
            clean.extend_from_slice(&filter.process(m, p));
        }
        let second = |x: &[f32], s: usize| x[s * RATE as usize..(s + 1) * RATE as usize].to_vec();
        let left = |s: usize| -> Vec<f32> { second(&clean, s).iter().zip(second(&near, s)).map(|(c, n)| c - n).collect() };

        let down = |s: usize| db(energy(&second(&echoed, s)), energy(&left(s)));
        // After three seconds the speakers are mostly gone.
        let before_talk = down(3);
        // While the user talks their words come through whole.
        let harm = db(energy(&said), energy(&left(4)));
        // And the talking did not make the filter forget the room.
        let after_talk = down(5);
        println!(
            "the filter alone: echo down {:.1} dB after 1 s, {before_talk:.1} dB after 3 s, {after_talk:.1} dB after the user spoke; \
             the user's words {harm:.1} dB above what is wrong with them",
            down(1)
        );
        assert!(before_talk > 25.0, "echo down {before_talk:.1} dB");
        assert!(harm > 15.0, "the user's words {harm:.1} dB above what is wrong with them");
        assert!(after_talk > 20.0, "echo down {after_talk:.1} dB after the user spoke");
    }

    #[test]
    fn the_canceller_passes_the_microphone_until_it_hears_the_speakers() {
        let n = 8 * RATE as usize;
        // Two seconds of nothing, then the model talks.
        let mut played = vec![0.0f32; 2 * RATE as usize];
        played.extend(voice(1, n - played.len()));
        let echoed = echo(&played, 700, &room(3));
        let near: Vec<f32> = voice(2, n).iter().map(|s| 0.02 * s).collect();
        let mic = add(&echoed, &near);

        let mut canceller = Canceller::new();
        let clean = run(&mut canceller, &mic, &played);
        // Nothing lost and nothing twice.
        assert_eq!(clean.len() + canceller.rest().len(), n);
        assert_eq!(canceller.rest(), &mic[clean.len()..]);
        // Before anything played, the microphone as it is.
        assert_eq!(clean[..2 * RATE as usize], mic[..2 * RATE as usize]);
        assert_eq!(canceller.delay(), Some(700));
        // By the last second the speakers are mostly gone. The room's own
        // sound, some 30 dB below them here, is as far down as they can go.
        let from = n - RATE as usize - BLOCK;
        let to = from + RATE as usize;
        let left: Vec<f32> = clean[from..to].iter().zip(&near[from..to]).map(|(c, n)| c - n).collect();
        let down = db(energy(&echoed[from..to]), energy(&left));
        assert!(down > 20.0, "echo down {down:.1} dB");
    }

    #[test]
    fn with_headphones_the_microphone_stays_as_it_is() {
        let n = 6 * RATE as usize;
        let played = voice(1, n);
        let mic = voice(2, n);
        let mut canceller = Canceller::new();
        let clean = run(&mut canceller, &mic, &played);
        assert_eq!(canceller.delay(), None);
        assert_eq!(clean, mic);
    }

    #[test]
    fn the_canceller_lets_go_when_the_speakers_are_no_longer_heard() {
        let n = 14 * RATE as usize;
        let gone = 5 * RATE as usize;
        let played = voice(1, n);
        let near = voice(2, n);
        // Speakers, and then headphones go in: the user alone.
        let mut mic = add(&echo(&played, 300, &room(3)), &near);
        mic[gone..].copy_from_slice(&near[gone..]);
        let mut canceller = Canceller::new();
        let early = run(&mut canceller, &mic[..gone], &played[..gone]);
        assert_eq!(canceller.delay(), Some(300));
        let late = run(&mut canceller, &mic[gone..], &played[gone..]);
        assert_eq!(canceller.delay(), None);
        // Nothing lost on the way, and the last seconds are the microphone
        // as it is.
        assert_eq!(early.len() + late.len(), n);
        assert_eq!(late[late.len() - 2 * RATE as usize..], mic[n - 2 * RATE as usize..]);
    }

    #[test]
    fn the_canceller_finds_the_speakers_again_when_the_output_changes() {
        let n = 12 * RATE as usize;
        let half = n / 2;
        let played = voice(1, n);
        // Laptop speakers, then a Bluetooth speaker: a quarter second later.
        let mut echoed = echo(&played, 300, &room(3));
        echoed[half..].copy_from_slice(&echo(&played, 4_300, &room(4))[half..]);
        let mut canceller = Canceller::new();
        let clean = run(&mut canceller, &echoed, &played);
        assert_eq!(canceller.delay(), Some(4_300));
        let from = n - RATE as usize - BLOCK;
        let to = from + RATE as usize;
        let down = db(energy(&echoed[from..to]), energy(&clean[from..to]));
        assert!(down > 20.0, "echo down {down:.1} dB");
    }

    /// A speaker that was handed `samples`, as its audio callback would.
    fn handed(speaker: &Speaker, samples: &[f32]) {
        let mut hand = speaker.hand();
        samples.iter().for_each(|s| hand.push(*s));
    }

    #[test]
    fn a_speaker_keeps_what_it_was_handed_until_it_is_taken() {
        let speaker = Speaker::new(8_000);
        assert!(!speaker.alive(), "nothing asked for yet");
        handed(&speaker, &[0.1, 0.2, 0.3]);
        assert!(speaker.alive());
        assert_eq!(speaker.take(), [0.1, 0.2, 0.3]);
        assert!(speaker.take().is_empty());
        // With nobody taking, the oldest go: two seconds stay.
        handed(&speaker, &vec![0.5; 20_000]);
        handed(&speaker, &[0.7]);
        let kept = speaker.take();
        assert_eq!(kept.len(), 16_000);
        assert_eq!(kept.last(), Some(&0.7));
    }

    #[test]
    fn the_way_in_gives_the_microphone_at_its_rate_when_nothing_plays() {
        let mut intake = Intake::new(48_000);
        let mic = voice(2, 48_000);
        let mut out = Vec::new();
        for chunk in mic.chunks(2_400) {
            out.extend(intake.take(chunk, None));
        }
        assert!((out.len() as i64 - 16_000).abs() <= 2, "{}", out.len());
        // A speaker nobody plays through changes nothing.
        let silent = Speaker::new(48_000);
        assert_eq!(intake.take(&mic[..2_400], Some(&silent)).len(), 800);
    }

    /// A call's voice through the way in, as the threads of a real call
    /// feed it: the device asks for sound in buffers of 512 at
    /// `speaker_rate`, the microphone hears the room at `mic_rate` and is
    /// read every 50 ms. Returns how many dB quieter the last second came
    /// out than it went in.
    fn call_through_the_way_in(speaker_rate: u32, mic_rate: u32) -> f64 {
        let voice = voice(1, 8 * RATE as usize);
        let played = Resampler::new(RATE, speaker_rate).process(&voice);
        let mic = Resampler::new(RATE, mic_rate).process(&echo(&voice, 600, &room(3)));
        let raw = Resampler::new(mic_rate, RATE).process(&mic);

        let speaker = Speaker::new(speaker_rate);
        let mut intake = Intake::new(mic_rate);
        let mut clean = Vec::new();
        let mut handed_to = 0;
        for (tick, chunk) in mic.chunks(mic_rate as usize / 20).enumerate() {
            // The device has asked for everything up to this moment.
            let until = ((tick + 1) * speaker_rate as usize / 20 / 512 * 512).min(played.len());
            for buffer in played[handed_to..until].chunks(512) {
                handed(&speaker, buffer);
            }
            handed_to = until;
            clean.extend(intake.take(chunk, Some(&speaker)));
        }
        assert!(intake.canceller.delay().is_some(), "the speakers were heard");
        // Nothing lost: all of the microphone came out, or waits.
        let waits = intake.canceller.rest().len() + intake.mic.len();
        assert!((clean.len() + waits).abs_diff(raw.len()) <= 2, "{} + {waits} of {}", clean.len(), raw.len());
        let from = clean.len() - RATE as usize;
        db(energy(&raw[from..clean.len()]), energy(&clean[from..]))
    }

    #[test]
    fn the_way_in_takes_the_call_out_of_the_microphone() {
        for (speaker_rate, mic_rate) in [(48_000, 48_000), (48_000, 44_100), (44_100, 44_100), (24_000, 16_000)] {
            let down = call_through_the_way_in(speaker_rate, mic_rate);
            println!("speaker {speaker_rate}, microphone {mic_rate}: echo down {down:.1} dB");
            assert!(down > 20.0, "speaker {speaker_rate}, microphone {mic_rate}: echo down {down:.1} dB");
        }
    }

    #[test]
    fn the_way_in_starts_over_with_another_speaker() {
        let voice = voice(1, 4 * RATE as usize);
        let played = Resampler::new(RATE, 48_000).process(&voice);
        let mic = echo(&voice, 600, &room(3));
        let first = Speaker::new(48_000);
        let mut intake = Intake::new(RATE);
        let (mut fed, mut given) = (0, 0);
        for (m, p) in mic.chunks(800).zip(played.chunks(2_400)) {
            handed(&first, p);
            fed += m.len();
            given += intake.take(m, Some(&first)).len();
        }
        assert!(intake.canceller.delay().is_some());
        // The call is dialled again: another output, nothing known of it.
        // What the first one's canceller still held comes out with it.
        let second = Speaker::new(48_000);
        handed(&second, &[0.0; 480]);
        fed += 800;
        given += intake.take(&mic[..800], Some(&second)).len();
        assert_eq!(intake.canceller.delay(), None);
        assert_eq!(given, fed);
        // From there the two stand side by side: 50 ms of each.
        handed(&second, &[0.0; 2_400]);
        assert_eq!(intake.take(&mic[..800], Some(&second)).len(), 800);
        // The call is over: the microphone alone.
        assert_eq!(intake.take(&mic[..800], None).len(), 800);
        assert!(intake.mic.is_empty() && intake.canceller.rest().is_empty());
    }

    #[test]
    fn the_way_in_does_not_wait_for_a_speaker_that_fell_behind() {
        let speaker = Speaker::new(RATE);
        let mut intake = Intake::new(RATE);
        let mic = voice(2, 16_000);
        let mut out = 0;
        for chunk in mic.chunks(800) {
            // The device asks for a tenth of what it should.
            handed(&speaker, &[0.0; 80]);
            out += intake.take(chunk, Some(&speaker)).len();
            assert!(intake.mic.len() <= MIC_AHEAD, "the microphone waits {} samples", intake.mic.len());
        }
        assert!(out >= mic.len() - MIC_AHEAD);
    }

    #[test]
    fn keys_struck_beside_the_microphone_do_not_undo_what_was_learned() {
        // A quiet speaker in a noisy room: its sound is 10 dB over the
        // room's.
        let n = 11 * RATE as usize;
        let played = voice(1, n);
        let echoed: Vec<f32> = echo(&played, 900, &room(3)).iter().map(|s| 0.05 * s).collect();
        let mut noise = Noise(9);
        let mut near: Vec<f32> = (0..n).map(|_| 0.002 * noise.next()).collect();
        // From the sixth second to the ninth a key every 300 ms: 30 ms of
        // noise, 20 dB over the speaker.
        let mut at = 6 * RATE as usize;
        while at + 480 < 9 * RATE as usize {
            for s in &mut near[at..at + 480] {
                *s += 0.15 * noise.next();
            }
            at += 4_800;
        }
        let mut canceller = Canceller::new();
        let clean = run(&mut canceller, &add(&echoed, &near), &played);
        let down = |sec: usize| {
            let r = sec * RATE as usize..(sec + 1) * RATE as usize;
            let left: Vec<f32> = clean[r.clone()].iter().zip(&near[r.clone()]).map(|(c, n)| c - n).collect();
            db(energy(&echoed[r]), energy(&left))
        };
        let (before, during, after) = (down(5), down(7), down(9));
        println!("keys beside the microphone: echo down {before:.1} dB before, {during:.1} dB while they are struck, {after:.1} dB after");
        assert!(before > 12.0 && during > 10.0 && after > 12.0, "{before:.1} {during:.1} {after:.1}");
    }

    /// What the canceller costs: a block of the filter, a look for the
    /// delay, and ten seconds of a call fed 50 ms at a time.
    /// `cargo test --release echo_cost -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn echo_cost() {
        let played = voice(1, 10 * RATE as usize);
        let mic = echo(&played, 300, &room(3));
        let mut filter = EchoPathFilter::new();
        let began = Instant::now();
        let mut blocks = 0;
        // Ten seconds are 625 whole blocks.
        for (m, p) in mic.chunks(BLOCK).zip(played.chunks(BLOCK)) {
            filter.process(m, p);
            blocks += 1;
        }
        let block = began.elapsed().as_secs_f64() * 1000.0 / f64::from(blocks);
        println!("one block of 16 ms: {block:.3} ms ({:.1}% of a core)", block / 16.0 * 100.0);
        let began = Instant::now();
        for _ in 0..10 {
            find_delay(&mic[..40_000], &played[..40_000], MAX_LAG);
        }
        println!("one look for the delay: {:.2} ms", began.elapsed().as_secs_f64() * 100.0);
        let mut canceller = Canceller::new();
        let (began, mut worst) = (Instant::now(), Duration::ZERO);
        for (m, p) in mic.chunks(800).zip(played.chunks(800)) {
            let tick = Instant::now();
            canceller.process(m, p);
            worst = worst.max(tick.elapsed());
        }
        println!(
            "10 s of a call: {:.0} ms, the slowest 50 ms tick {:.1} ms",
            began.elapsed().as_secs_f64() * 1000.0,
            worst.as_secs_f64() * 1000.0
        );
    }

    /// Plays a text through the speakers, hears it with the microphone, and
    /// says how much of it the canceller takes out. Makes sound, and needs
    /// the microphone's permission. It uses the default output and input:
    /// `PROBE_SPEAKER` and `PROBE_MIC` name others, by a part of their
    /// names ("MacBook Pro Speakers"), without changing the defaults. With
    /// `PROBE_OUT=<folder>` it leaves `echo-raw.wav` and `echo-clean.wav`
    /// there to listen to.
    /// `cargo test --release echo_probe -- --ignored --nocapture`
    #[test]
    #[ignore]
    #[cfg(target_os = "macos")]
    fn echo_probe() {
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
        let text = "This is the voice of a live call. It comes out of the speakers and goes back into the \
                    microphone, and the canceller takes it out again. One, two, three, four, five, six, seven, \
                    eight, nine, ten. The quick brown fox jumps over the lazy dog, and then it does it again.";
        let wav = std::env::temp_dir().join(format!("open-skydive-echo-{}.wav", std::process::id()));
        let said = std::process::Command::new("/usr/bin/say")
            .arg("-o")
            .arg(&wav)
            .arg("--data-format=LEI16@24000")
            .arg(text)
            .status();
        assert!(said.is_ok_and(|s| s.success()), "say failed");
        let pcm: Vec<i16> = hound::WavReader::open(&wav).expect("wav").samples::<i16>().filter_map(Result::ok).collect();
        let _ = std::fs::remove_file(&wav);

        let host = cpal::default_host();
        let device = match std::env::var("PROBE_MIC") {
            Ok(name) => host
                .input_devices()
                .expect("microphones")
                .find(|d| d.description().is_ok_and(|d| d.name().contains(&name)))
                .unwrap_or_else(|| panic!("no microphone named {name:?}")),
            Err(_) => host.default_input_device().expect("microphone"),
        };
        let conf = device.default_input_config().expect("microphone config");
        println!(
            "microphone: {} at {} Hz",
            device.description().map(|d| d.name().to_string()).unwrap_or_default(),
            conf.sample_rate()
        );
        let (mic_rate, channels) = (conf.sample_rate(), conf.channels() as usize);
        let heard = Arc::new(Mutex::new(Vec::<f32>::new()));
        let into = heard.clone();
        let stream = device
            .build_input_stream(
                conf.into(),
                move |d: &[f32], _: &cpal::InputCallbackInfo| {
                    into.lock().extend(d.chunks(channels).map(|c| c.iter().sum::<f32>() / channels as f32));
                },
                |e| eprintln!("microphone: {e}"),
                None,
            )
            .expect("microphone stream");
        stream.play().expect("microphone");

        // What the canceller says in the log, on the terminal.
        let _ = env_logger::Builder::new().filter_level(log::LevelFilter::Debug).is_test(true).try_init();
        let player = match std::env::var("PROBE_SPEAKER") {
            Ok(name) => crate::realtime::player::Player::named(&name),
            Err(_) => crate::realtime::player::Player::new(),
        }
        .expect("speaker");
        let speaker = player.speaker();
        println!("speaker: {} at {} Hz", std::env::var("PROBE_SPEAKER").unwrap_or_else(|_| "the default output".into()), speaker.rate());
        let mut intake = Intake::new(mic_rate);
        let mut to_rate = Resampler::new(mic_rate, RATE);
        let (mut raw, mut clean) = (Vec::new(), Vec::new());
        let mut tick = |raw: &mut Vec<f32>, clean: &mut Vec<f32>| {
            std::thread::sleep(Duration::from_millis(50));
            let fresh = std::mem::take(&mut *heard.lock());
            raw.extend(to_rate.process(&fresh));
            clean.extend(intake.take(&fresh, Some(&speaker)));
        };
        // Two seconds of the room alone, then the voice, then half a
        // second more for the room to die away.
        let began = Instant::now();
        while began.elapsed() < Duration::from_secs(2) {
            tick(&mut raw, &mut clean);
        }
        let voice_from = raw.len();
        player.play(&pcm, 24_000);
        while player.is_playing() {
            tick(&mut raw, &mut clean);
        }
        let voice_to = raw.len();
        for _ in 0..10 {
            tick(&mut raw, &mut clean);
        }
        drop(stream);

        match intake.canceller.delay() {
            Some(delay) => println!("the microphone hears the speakers {} ms later", delay * 1000 / RATE as usize),
            None => println!("the microphone did not hear the speakers (headphones, or the sound is off)"),
        }
        // Half second by half second, in dB below full scale. The middle
        // one of them counts: a door or a key does not decide the number.
        // The room alone is its quietest half second, for the same reason.
        let n = raw.len().min(clean.len());
        let half = RATE as usize / 2;
        let level = |x: &[f32]| db(energy(x) / x.len() as f64, 1.0);
        let middle = |mut levels: Vec<f64>| {
            levels.sort_by(f64::total_cmp);
            levels.get(levels.len() / 2).copied().unwrap_or(f64::NAN)
        };
        let room = (0..voice_from.saturating_sub(half) / half)
            .map(|i| level(&raw[i * half..(i + 1) * half]))
            .fold(f64::INFINITY, f64::min);
        // From a second into the voice: the delay has been found by then.
        let windows: Vec<usize> = (voice_from + RATE as usize..voice_to.min(n).saturating_sub(half)).step_by(half).collect();
        let with = middle(windows.iter().map(|&at| level(&raw[at..at + half])).collect());
        let without = middle(windows.iter().map(|&at| level(&clean[at..at + half])).collect());
        let downs: Vec<f64> = windows.iter().map(|&at| level(&raw[at..at + half]) - level(&clean[at..at + half])).collect();
        println!("the room alone: {room:.1} dBFS");
        println!("with the speakers: {with:.1} dBFS, {:.1} dB over the room", with - room);
        println!(
            "after the canceller: {without:.1} dBFS, {:.1} dB quieter (half seconds: {:.1} to {:.1})",
            middle(downs.clone()),
            downs.iter().copied().fold(f64::INFINITY, f64::min),
            downs.iter().copied().fold(f64::NEG_INFINITY, f64::max)
        );
        if without - room < 3.0 {
            println!("that is down to the room's own sound: turn the speakers up to see how much more it takes out");
        }
        if let Some(dir) = std::env::var_os("PROBE_OUT") {
            let spec = hound::WavSpec { channels: 1, sample_rate: RATE, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
            for (name, samples) in [("echo-raw.wav", &raw), ("echo-clean.wav", &clean)] {
                let path = std::path::Path::new(&dir).join(name);
                let mut writer = hound::WavWriter::create(&path, spec).expect("wav");
                for s in samples.iter() {
                    writer.write_sample((s.clamp(-1.0, 1.0) * 32767.0) as i16).expect("wav");
                }
                writer.finalize().expect("wav");
                println!("{}", path.display());
            }
        }
    }
}

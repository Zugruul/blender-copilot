//! The three limits of a streaming turn: time to the first token, the gap
//! between deltas and the total. The clock starts when the question goes to
//! the CLI, so time in the ask queue never counts.

use std::time::{Duration, Instant};

use crate::backend::Limits;

/// How long a backend waits for the turn's end after it sent an interrupt
/// for a time-out, before it kills the process.
pub(crate) const INTERRUPT_GRACE: Duration = Duration::from_secs(3);

/// The longest single wait, so the Stop flag is seen quickly.
pub(crate) const TICK: Duration = Duration::from_millis(50);

/// The clock of one turn.
#[derive(Debug, Clone, Copy)]
pub(crate) struct TurnClock {
    limits: Limits,
    start: Instant,
    first: Option<Instant>,
    last: Instant,
}

impl TurnClock {
    /// Starts the clock now.
    pub(crate) fn start(limits: Limits) -> TurnClock {
        let now = Instant::now();
        TurnClock {
            limits,
            start: now,
            first: None,
            last: now,
        }
    }

    /// A delta came.
    pub(crate) fn delta(&mut self) {
        let now = Instant::now();
        self.first.get_or_insert(now);
        self.last = now;
    }

    /// Milliseconds from the start to the first delta.
    pub(crate) fn ttft_ms(&self) -> Option<f64> {
        self.first
            .map(|f| f.duration_since(self.start).as_secs_f64() * 1000.0)
    }

    /// Milliseconds since the start.
    pub(crate) fn total_ms(&self) -> f64 {
        self.start.elapsed().as_secs_f64() * 1000.0
    }

    /// The next wait (at most [`TICK`]), or the limit that ran out.
    pub(crate) fn wait(&self) -> Result<Duration, &'static str> {
        let now = Instant::now();
        let total = (self.start + self.limits.total).saturating_duration_since(now);
        if total.is_zero() {
            return Err("total");
        }
        let phase = match self.first {
            None => {
                let left = (self.start + self.limits.first_token).saturating_duration_since(now);
                if left.is_zero() {
                    return Err("first token");
                }
                left
            }
            Some(_) => {
                let left = (self.last + self.limits.gap).saturating_duration_since(now);
                if left.is_zero() {
                    return Err("gap");
                }
                left
            }
        };
        Ok(total.min(phase).min(TICK))
    }
}

/// Holds back the highlight JSON line of a streaming answer, so it never
/// shows in the panel and is never spoken.
///
/// Text of a line streams at once, unless the line starts with `{` or a
/// code fence. Such a line is held until it ends: a `{"highlight": ...}`
/// line is dropped, a fence line waits for the next line (fences around
/// the highlight line are dropped), any other line shows at its end.
#[derive(Debug, Default, Clone)]
pub struct DeltaFilter {
    pending: String,
    fences: String,
    mode: LineMode,
    /// The last line was the highlight line: a fence right after it
    /// closes its block and never shows.
    after_highlight: bool,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum LineMode {
    /// Only whitespace so far.
    #[default]
    Undecided,
    /// The line streams.
    Streaming,
    /// The line is held until it ends.
    Held,
}

fn is_highlight_line(line: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(line.trim())
        .ok()
        .is_some_and(|v| v.get("highlight").is_some())
}

fn is_fence(line: &str) -> bool {
    line.trim_start().starts_with("```")
}

impl DeltaFilter {
    /// Adds a delta; returns the text that may show now.
    pub fn push(&mut self, delta: &str) -> String {
        let mut out = String::new();
        for c in delta.chars() {
            if c == '\n' {
                match self.mode {
                    LineMode::Undecided => {
                        out.push_str(&std::mem::take(&mut self.fences));
                        out.push_str(&std::mem::take(&mut self.pending));
                        out.push('\n');
                    }
                    LineMode::Streaming => out.push('\n'),
                    LineMode::Held => {
                        let line = std::mem::take(&mut self.pending);
                        if is_highlight_line(&line) {
                            self.fences.clear();
                            self.after_highlight = true;
                        } else if is_fence(&line) && self.after_highlight {
                            self.after_highlight = false;
                        } else if is_fence(&line) {
                            self.fences.push_str(&line);
                            self.fences.push('\n');
                        } else {
                            self.after_highlight = false;
                            out.push_str(&std::mem::take(&mut self.fences));
                            out.push_str(&line);
                            out.push('\n');
                        }
                    }
                }
                self.mode = LineMode::Undecided;
                continue;
            }
            match self.mode {
                LineMode::Undecided => {
                    self.pending.push(c);
                    if !c.is_whitespace() {
                        if c == '{' || c == '`' {
                            self.mode = LineMode::Held;
                        } else {
                            self.mode = LineMode::Streaming;
                            self.after_highlight = false;
                            out.push_str(&std::mem::take(&mut self.fences));
                            out.push_str(&std::mem::take(&mut self.pending));
                        }
                    }
                }
                LineMode::Streaming => out.push(c),
                LineMode::Held => self.pending.push(c),
            }
        }
        out
    }

    /// The end of the stream: held fence lines and a held last line show
    /// now, unless the last line is the highlight line (then its fences
    /// go with it).
    pub fn finish(&mut self) -> String {
        let line = std::mem::take(&mut self.pending);
        let fences = std::mem::take(&mut self.fences);
        let mode = std::mem::take(&mut self.mode);
        let after_highlight = std::mem::take(&mut self.after_highlight);
        match mode {
            LineMode::Held if is_highlight_line(&line) => String::new(),
            LineMode::Held if after_highlight && is_fence(&line) => String::new(),
            LineMode::Held => fences + &line,
            _ if line.trim().is_empty() && fences.is_empty() => String::new(),
            _ => fences,
        }
    }
}

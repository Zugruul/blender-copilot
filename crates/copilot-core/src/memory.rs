//! Conversation memory: the last turns of one session, in RAM only.
//!
//! Turns are kept in question order (by ask sequence number), not in the
//! order the answers finish. The oldest question goes first when the memory
//! holds more than [`MAX_TURNS`] turns or more than [`TOKEN_BUDGET`] tokens.
//! Nothing is written to disk; the API key never reaches this module.

use std::collections::VecDeque;
use std::fmt;

/// The most turns kept.
pub const MAX_TURNS: usize = 8;

/// The most estimated tokens kept.
pub const TOKEN_BUDGET: usize = 1_200;

/// The token estimate of a text: one token per 4 chars, rounded up.
pub fn estimate_tokens(text: &str) -> usize {
    text.chars().count().div_ceil(4)
}

/// One question and its answer.
#[derive(Clone, PartialEq, Eq)]
pub struct Turn {
    /// The question text.
    pub question: String,
    /// The answer text.
    pub answer: String,
}

impl Turn {
    /// The estimated tokens of the question and the answer.
    pub fn tokens(&self) -> usize {
        estimate_tokens(&self.question) + estimate_tokens(&self.answer)
    }

    /// Cuts the answer, then the question, until the turn fits `budget`.
    fn cut_to(&mut self, budget: usize) {
        let keep_answer = budget.saturating_sub(estimate_tokens(&self.question)) * 4;
        cut_chars(&mut self.answer, keep_answer);
        if self.tokens() > budget {
            self.answer.clear();
            cut_chars(&mut self.question, budget * 4);
        }
    }
}

fn cut_chars(text: &mut String, max_chars: usize) {
    if let Some((index, _)) = text.char_indices().nth(max_chars) {
        text.truncate(index);
    }
}

impl fmt::Debug for Turn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Turn")
            .field("question_chars", &self.question.chars().count())
            .field("answer_chars", &self.answer.chars().count())
            .finish()
    }
}

/// The turns of one session.
#[derive(Clone)]
pub struct Conversation {
    turns: VecDeque<(u64, Turn)>,
    max_turns: usize,
    budget: usize,
}

impl Default for Conversation {
    fn default() -> Self {
        Conversation::with_limits(MAX_TURNS, TOKEN_BUDGET)
    }
}

impl Conversation {
    /// An empty conversation with the default limits.
    pub fn new() -> Self {
        Self::default()
    }

    /// An empty conversation that keeps at most `max_turns` turns and
    /// `budget` estimated tokens.
    pub fn with_limits(max_turns: usize, budget: usize) -> Self {
        Conversation {
            turns: VecDeque::new(),
            max_turns: max_turns.max(1),
            budget: budget.max(1),
        }
    }

    /// The token budget.
    pub fn budget(&self) -> usize {
        self.budget
    }

    /// Changes the limits; the oldest turns go when the memory is over them.
    pub fn set_limits(&mut self, max_turns: usize, budget: usize) {
        self.max_turns = max_turns.max(1);
        self.budget = budget.max(1);
        self.trim();
    }

    fn trim(&mut self) {
        while self.turns.len() > self.max_turns || self.tokens() > self.budget {
            self.turns.pop_front();
        }
    }

    /// Stores a turn at its ask sequence number, then trims.
    pub fn insert(&mut self, seq: u64, mut turn: Turn) {
        if turn.tokens() > self.budget {
            turn.cut_to(self.budget);
        }
        let at = self.turns.partition_point(|(s, _)| *s <= seq);
        self.turns.insert(at, (seq, turn));
        self.trim();
    }

    /// The turns with their ask sequence numbers, oldest question first.
    pub fn entries(&self) -> Vec<(u64, Turn)> {
        self.turns.iter().cloned().collect()
    }

    /// Drops the turns asked before `seq`.
    pub fn drop_before(&mut self, seq: u64) {
        self.turns.retain(|(s, _)| *s >= seq);
    }

    /// The turns, oldest question first.
    pub fn turns(&self) -> Vec<Turn> {
        self.turns.iter().map(|(_, turn)| turn.clone()).collect()
    }

    /// The number of turns.
    pub fn len(&self) -> usize {
        self.turns.len()
    }

    /// `true` when no turn is stored.
    pub fn is_empty(&self) -> bool {
        self.turns.is_empty()
    }

    /// The estimated tokens of all turns.
    pub fn tokens(&self) -> usize {
        self.turns.iter().map(|(_, turn)| turn.tokens()).sum()
    }

    /// Drops every turn.
    pub fn clear(&mut self) {
        self.turns.clear();
    }
}

impl fmt::Debug for Conversation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Conversation")
            .field("turns", &self.len())
            .field("tokens", &self.tokens())
            .finish()
    }
}

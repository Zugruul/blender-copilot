//! Conversation memory: the last turns of one session, in RAM only.

/// One question and its answer.
#[derive(Clone, PartialEq, Eq)]
pub struct Turn {
    /// The question text.
    pub question: String,
    /// The answer text.
    pub answer: String,
}

impl std::fmt::Debug for Turn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Turn")
            .field("question_chars", &self.question.chars().count())
            .field("answer_chars", &self.answer.chars().count())
            .finish()
    }
}

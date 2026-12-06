//! Tests for the conversation memory.

use copilot_core::memory::{estimate_tokens, Conversation, Turn, MAX_TURNS, TOKEN_BUDGET};

fn turn(q: &str, a: &str) -> Turn {
    Turn {
        question: q.to_string(),
        answer: a.to_string(),
    }
}

#[test]
fn limits_follow_the_plan() {
    assert_eq!(MAX_TURNS, 8);
    assert_eq!(TOKEN_BUDGET, 1_200);
    assert_eq!(estimate_tokens("abcd"), 1);
    assert_eq!(estimate_tokens("abcde"), 2);
    assert_eq!(estimate_tokens(""), 0);
}

#[test]
fn oldest_turns_go_first_past_eight() {
    let mut memory = Conversation::new();
    for seq in 1..=10 {
        memory.insert(seq, turn(&format!("q{seq}"), "a"));
    }
    assert_eq!(memory.len(), 8);
    let turns = memory.turns();
    assert_eq!(turns[0].question, "q3");
    assert_eq!(turns[7].question, "q10");
}

#[test]
fn oldest_turns_go_first_past_the_token_budget() {
    let mut memory = Conversation::new();
    let answer = "x".repeat(400 * 4 - 8); // 400 tokens with the question
    for seq in 1..=4 {
        memory.insert(seq, turn(&format!("q{seq}-xx"), &answer));
    }
    assert!(memory.tokens() <= TOKEN_BUDGET, "{}", memory.tokens());
    assert_eq!(memory.len(), 3);
    assert_eq!(memory.turns()[0].question, "q2-xx");
}

#[test]
fn one_turn_larger_than_the_budget_is_cut_to_fit() {
    let mut memory = Conversation::new();
    memory.insert(1, turn("big", &"é".repeat(10_000)));
    assert_eq!(memory.len(), 1);
    assert!(memory.tokens() <= TOKEN_BUDGET);
    assert!(memory.tokens() > TOKEN_BUDGET - 10);
    assert_eq!(memory.turns()[0].question, "big");
}

#[test]
fn turns_are_kept_in_ask_order_not_finish_order() {
    let mut memory = Conversation::new();
    memory.insert(2, turn("B", "b"));
    memory.insert(1, turn("A", "a"));
    memory.insert(3, turn("C", "c"));
    let questions: Vec<String> = memory.turns().into_iter().map(|t| t.question).collect();
    assert_eq!(questions, ["A", "B", "C"]);
}

#[test]
fn clear_empties_the_memory() {
    let mut memory = Conversation::new();
    memory.insert(1, turn("q", "a"));
    memory.clear();
    assert_eq!(memory.len(), 0);
    assert_eq!(memory.tokens(), 0);
}

#[test]
fn debug_shows_counts_only() {
    let mut memory = Conversation::new();
    memory.insert(1, turn("secret question", "private answer"));
    let debug = format!("{memory:?}");
    assert!(!debug.contains("secret"), "{debug}");
    assert!(!debug.contains("private"), "{debug}");
    assert!(debug.contains("turns"), "{debug}");
}

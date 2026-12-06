//! Tests for latency and cost accounting.

use copilot_core::accounting::{cost_usd, price_for, TokenCounts};
use copilot_core::provider::ProviderId;

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

#[test]
fn known_models_have_prices() {
    let p = price_for(ProviderId::Xai, "grok-4.3").unwrap();
    assert!(close(p.input_per_million, 1.25));
    assert!(close(p.cached_input_per_million, 0.20));
    assert!(close(p.output_per_million, 2.50));
    let p = price_for(ProviderId::Xai, "grok-4.7").unwrap();
    assert!(close(p.input_per_million, 2.00));
    assert!(close(p.cached_input_per_million, 0.50));
    assert!(close(p.output_per_million, 6.00));
    assert!(price_for(ProviderId::Xai, "unknown-model").is_none());
}

#[test]
fn cost_matches_the_plan_examples() {
    // Plan A.5: 1,000 in + 250 out with grok-4.3 = $0.001875.
    let tokens = TokenCounts {
        input: 1_000,
        cached_input: 0,
        output: 250,
        reasoning: 0,
    };
    assert!(close(
        cost_usd(ProviderId::Xai, "grok-4.3", &tokens).unwrap(),
        0.001_875
    ));
    // Plan A.5: grok-4.7 with 1,000 reasoning tokens inside 1,250 output = $0.0095.
    let tokens = TokenCounts {
        input: 1_000,
        cached_input: 0,
        output: 1_250,
        reasoning: 1_000,
    };
    assert!(close(
        cost_usd(ProviderId::Xai, "grok-4.7", &tokens).unwrap(),
        0.0095
    ));
}

#[test]
fn cached_input_uses_the_cached_price() {
    let tokens = TokenCounts {
        input: 1_000,
        cached_input: 400,
        output: 0,
        reasoning: 0,
    };
    // 600 × 1.25/1M + 400 × 0.20/1M
    assert!(close(
        cost_usd(ProviderId::Xai, "grok-4.3", &tokens).unwrap(),
        0.000_83
    ));
}

#[test]
fn unknown_model_has_no_cost() {
    assert!(cost_usd(ProviderId::Xai, "other", &TokenCounts::default()).is_none());
}

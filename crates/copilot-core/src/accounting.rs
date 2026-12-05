//! Latency and cost accounting per answer.

use serde::{Deserialize, Serialize};

/// The price of one model, in USD per 1M tokens.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Price {
    /// Uncached input tokens.
    pub input_per_million: f64,
    /// Cached input tokens.
    pub cached_input_per_million: f64,
    /// Output tokens (reasoning tokens bill as output).
    pub output_per_million: f64,
}

/// Prices for prompts under 200k tokens.
///
/// Source: <https://docs.grok.com/docs/models> (`docs.x.ai/docs/models`
/// redirects there), read on 2026-12-05.
const PRICES: &[(&str, Price)] = &[
    (
        "grok-4.3",
        Price {
            input_per_million: 1.25,
            cached_input_per_million: 0.20,
            output_per_million: 2.50,
        },
    ),
    (
        "grok-4.7",
        Price {
            input_per_million: 2.00,
            cached_input_per_million: 0.50,
            output_per_million: 6.00,
        },
    ),
];

/// The price of a model, or `None` for a model not in the table.
pub fn price_for(model: &str) -> Option<Price> {
    PRICES
        .iter()
        .find(|(name, _)| *name == model)
        .map(|(_, price)| *price)
}

/// Token counts from the `usage` field of an xAI reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TokenCounts {
    /// All input tokens, cached ones included.
    pub input: u64,
    /// The cached part of `input`.
    pub cached_input: u64,
    /// All output tokens. Like the OpenAI-compatible Responses API, this
    /// count includes the reasoning tokens.
    pub output: u64,
    /// The reasoning part of `output`, shown for information.
    pub reasoning: u64,
}

/// The cost of one answer in USD, or `None` for a model without a price.
pub fn cost_usd(model: &str, tokens: &TokenCounts) -> Option<f64> {
    let price = price_for(model)?;
    let cached = tokens.cached_input.min(tokens.input);
    let uncached = tokens.input - cached;
    let micro_usd = uncached as f64 * price.input_per_million
        + cached as f64 * price.cached_input_per_million
        + tokens.output as f64 * price.output_per_million;
    Some(micro_usd / 1_000_000.0)
}

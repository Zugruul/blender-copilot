//! Latency and cost accounting per answer.

use serde::{Deserialize, Serialize};

use crate::provider::ProviderId;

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

const fn price(input: f64, cached_input: f64, output: f64) -> Price {
    Price {
        input_per_million: input,
        cached_input_per_million: cached_input,
        output_per_million: output,
    }
}

/// Prices per provider and model, standard tier, short prompts.
///
/// Sources:
/// - xAI: <https://docs.grok.com/docs/models> (`docs.x.ai/docs/models`
///   redirects there), read on 2026-12-05. Prompts under 200k tokens.
/// - Anthropic: the models table of the `claude-api` skill (first-party API
///   rates, cached 2026-11-03), read on 2026-12-06; the live page is
///   <https://platform.claude.com/docs/en/about-claude/pricing>. Claude
///   Haiku 5.5: prompts up to 100K tokens. Cache reads are 10 % of the input
///   price (the skill gives $0.10 for Sonnet 5.5 and $0.20 for Opus 5.5; the
///   Haiku 5.5 value $0.01 follows the same rule). Cache writes are not
///   priced: the core sets no cache breakpoint.
/// - OpenAI: <https://developers.openai.com/api/docs/pricing>
///   (`platform.openai.com/docs/pricing` redirects there), read on
///   2026-12-06. Prompts up to 272K tokens.
const PRICES: &[(ProviderId, &str, Price)] = &[
    (ProviderId::Xai, "grok-4.3", price(1.25, 0.20, 2.50)),
    (ProviderId::Xai, "grok-4.7", price(2.00, 0.50, 6.00)),
    (
        ProviderId::Anthropic,
        "claude-haiku-5-5",
        price(0.10, 0.01, 0.50),
    ),
    (
        ProviderId::Anthropic,
        "claude-sonnet-5-5",
        price(2.00, 0.10, 10.00),
    ),
    (
        ProviderId::Anthropic,
        "claude-opus-5-5",
        price(4.00, 0.20, 20.00),
    ),
    (ProviderId::OpenAi, "gpt-6-luna", price(0.10, 0.01, 0.50)),
    (ProviderId::OpenAi, "gpt-6.1-terra", price(1.00, 0.05, 5.00)),
    (ProviderId::OpenAi, "gpt-6.2-sol", price(2.00, 0.10, 10.00)),
];

/// The price of a provider's model, or `None` for a model not in the table.
pub fn price_for(provider: ProviderId, model: &str) -> Option<Price> {
    PRICES
        .iter()
        .find(|(id, name, _)| *id == provider && *name == model)
        .map(|(_, _, price)| *price)
}

/// Token counts from the `usage` field of a reply.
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
pub fn cost_usd(provider: ProviderId, model: &str, tokens: &TokenCounts) -> Option<f64> {
    let price = price_for(provider, model)?;
    let cached = tokens.cached_input.min(tokens.input);
    let uncached = tokens.input - cached;
    let micro_usd = uncached as f64 * price.input_per_million
        + cached as f64 * price.cached_input_per_million
        + tokens.output as f64 * price.output_per_million;
    Some(micro_usd / 1_000_000.0)
}

// Synchronous LLM budgets. Exceeding a budget rejects the request, never truncates it.
const LLM_PREVIEW_MAX_ROWS: usize = 20;
const LLM_REQUEST_MAX_BYTES: usize = 128 * 1024;
// Conservative tokenizer-independent text estimate: at most one token per UTF-8 byte.
// This is a request budget, not a claim about the provider's actual billed token count.
const LLM_INPUT_TOKEN_UPPER_BOUND: usize = 32 * 1024;
// Preserve the existing advanced-settings public ceiling.
const LLM_MAX_OUTPUT_TOKENS: i64 = 200_000;
const LLM_PROVIDER_RESPONSE_MAX_BYTES: usize = 1_048_576;
const LLM_PROVIDER_TIMEOUT_SECONDS: u64 = 120;
const LLM_PROVIDER_CONCURRENCY: usize = 4;
const LLM_CALLS_PER_WINDOW: usize = 10;
const LLM_RATE_WINDOW_SECONDS: u64 = 60;
static LLM_PROVIDER_SLOTS: tokio::sync::Semaphore =
    tokio::sync::Semaphore::const_new(LLM_PROVIDER_CONCURRENCY);

fn reserve_llm_provider_slot(
    slots: &tokio::sync::Semaphore,
) -> Result<tokio::sync::SemaphorePermit<'_>, ImportV2RouteResponse> {
    slots.try_acquire().map_err(|_| {
        llm_contract_error_response(
            "LLM concurrency limit reached; retry when the current request finishes",
            "LLM_BUSY",
            429,
        )
    })
}

fn validate_llm_request_budget(
    context: &LlmProviderRequestContext,
    prompt: &str,
    serialized: &str,
) -> Result<(), ImportV2RouteResponse> {
    let estimated = context.system_prompt.len().saturating_add(prompt.len());
    let exceeded = if serialized.len() > LLM_REQUEST_MAX_BYTES {
        Some((
            "LLM_REQUEST_TOO_LARGE",
            "LLM request is too large; reduce transaction text or candidate context",
            serialized.len(),
            LLM_REQUEST_MAX_BYTES,
        ))
    } else if estimated > LLM_INPUT_TOKEN_UPPER_BOUND {
        Some(("LLM_INPUT_TOKEN_LIMIT", "LLM input exceeds the conservative token budget; reduce transaction text or candidate context", estimated, LLM_INPUT_TOKEN_UPPER_BOUND))
    } else if context.max_tokens <= 0 || context.max_tokens > LLM_MAX_OUTPUT_TOKENS {
        Some((
            "LLM_OUTPUT_TOKEN_LIMIT",
            "LLM output token setting exceeds the supported budget",
            usize::try_from(context.max_tokens).unwrap_or(0),
            LLM_MAX_OUTPUT_TOKENS as usize,
        ))
    } else {
        None
    };
    if let Some((code, message, observed, limit)) = exceeded {
        let mut response = llm_contract_error_response(message, code, 422);
        response.body["data"] = json!({"observed":observed,"limit":limit,"processed_count":0});
        return Err(response);
    }
    Ok(())
}

fn validate_llm_recommendation_ids(
    values: &[Value],
    ids: &BTreeSet<i64>,
) -> Result<(), ImportV2RouteResponse> {
    let mut seen = BTreeSet::new();
    if values.iter().any(|value| {
        let id = preview_id_from_llm_value(value);
        id <= 0 || !ids.contains(&id) || !seen.insert(id)
    }) {
        return Err(llm_contract_error_response("LLM response contains duplicate or out-of-scope preview IDs; no recommendations were applied", "LLM_RESPONSE_SCOPE_INVALID", 503));
    }
    Ok(())
}

//! Product client names (ADR-011 §1): persist `claude|cursor|opencode|codex|antigravity|grok|gemini|factory|acp`
//! only (`gemini` is the native Gemini CLI, `factory` is Factory's `droid`, `acp` the generic client, all ADR-030, additive). `grok` is Grok Build, the Cursor CLI's successor (ADR-019 amendment 2026-12-08 (c));
//! `cursor` stays the legacy `cursor-agent`.

/// Map a binary / alias / product id to the persisted product name.
/// Unknown ids (`shell`, `pi`, …) pass through unchanged.
pub fn normalize_client_name(raw: &str) -> &str {
    match raw {
        "claude" | "claude-code" => "claude",
        "cursor" | "cursor-agent" | "agent" => "cursor",
        "opencode" => "opencode",
        "codex" => "codex",
        "agy" | "antigravity" => "antigravity",
        "grok" | "grok-build" => "grok",
        "factory" | "droid" => "factory",
        "gemini" | "gemini-cli" => "gemini",
        other => other,
    }
}

/// True when `name` is one of the product clients (after normalisation).
pub fn is_product_client(name: &str) -> bool {
    matches!(
        normalize_client_name(name),
        "claude" | "cursor" | "opencode" | "codex" | "antigravity" | "grok" | "gemini" | "factory" | "acp"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aliases_map_to_product_names() {
        let cases = [
            ("claude", "claude"),
            ("claude-code", "claude"),
            ("cursor", "cursor"),
            ("cursor-agent", "cursor"),
            ("agent", "cursor"),
            ("opencode", "opencode"),
            ("codex", "codex"),
            ("agy", "antigravity"),
            ("antigravity", "antigravity"),
            ("grok", "grok"),
            ("droid", "factory"),
            ("factory", "factory"),
            ("gemini", "gemini"),
            ("gemini-cli", "gemini"),
            ("shell", "shell"),
            ("pi", "pi"),
        ];
        for (raw, want) in cases {
            assert_eq!(normalize_client_name(raw), want, "raw={raw}");
        }
        assert!(is_product_client("agent"));
        assert!(is_product_client("grok"));
        assert!(is_product_client("agy"));
        assert!(is_product_client("acp"));
        assert!(!is_product_client("shell"));
    }
}

pub(super) fn icon(name: &str) -> String {
    let path = match name {
        "layers" => "m12 3 9 5-9 5-9-5 9-5Zm-9 9 9 5 9-5M3 16l9 5 9-5",
        "activity" => "M3 12h4l3-8 4 16 3-8h4",
        "queue" => "M4 6h16M4 12h12M4 18h8",
        "book" => "M12 6c-3-2-6-2-9-1v14c3-1 6-1 9 1 3-2 6-2 9-1V5c-3-1-6-1-9 1Zm0 0v14",
        "server" => "M4 3h16v7H4zM4 14h16v7H4zM7 6.5h.01M7 17.5h.01",
        "play" => "m9 5 11 7-11 7V5Z",
        "clock" => "M12 8v4l3 2M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0",
        "search" => "M21 21l-6-6M17 10a7 7 0 1 1-14 0 7 7 0 0 1 14 0",
        "plus" => "M5 12h14M12 5v14",
        "pause" => "M9 8v8m6-8v8M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0",
        "alert" => "M12 7v6m0 3v.1M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0",
        "upload" => "M12 16V3m-5 5 5-5 5 5M4 15v5h16v-5",
        "refresh" => "M20 7v5h-5M4 17v-5h5M5 8a8 8 0 0 1 13-3l2 3M4 16l2 3a8 8 0 0 0 13-3",
        "close" => "m6 6 12 12M6 18 18 6",
        "copy" => "M9 9h12v12H9zM15 6V3H3v12h3",
        "globe" => "M3 12h18M12 3c5 5 5 13 0 18-5-5-5-13 0-18M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0",
        "out" => "M9 4H4v16h5M12 12h9m-4-4 4 4-4 4",
        "arrow" => "m9 5 7 7-7 7",
        "shield" => "m12 3 8 3v6c0 5-8 9-8 9s-8-4-8-9V6l8-3Z",
        "check" => "m5 12 4 4 10-10",
        "trash" => "M3 6h18M9 6V3h6v3M6 6l1 15h10l1-15M10 10v7m4-7v7",
        _ => "m8 7-5 5 5 5m8-10 5 5-5 5M14 4l-4 16",
    };
    format!(
        r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="{path}"/></svg>"#
    )
}

/// The API owns family detection. Unknown families use the neutral local asset.
pub(super) fn model_avatar(family: &str) -> String {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let (accent, svg): (&str, &[u8]) = match family {
        "qwen" => ("#6336e7", include_bytes!("model-icons/qwen.svg")),
        "deepseek" => ("#4d6bfe", include_bytes!("model-icons/deepseek.svg")),
        "glm" => ("#3859ff", include_bytes!("model-icons/glm.svg")),
        "kimi" => ("#1783ff", include_bytes!("model-icons/kimi.svg")),
        "minimax" => ("#e2167e", include_bytes!("model-icons/minimax.svg")),
        "internlm" => ("#4b65a5", include_bytes!("model-icons/internlm.svg")),
        "yi" => ("#00a870", include_bytes!("model-icons/yi.svg")),
        "baichuan" => ("#ff7a33", include_bytes!("model-icons/baichuan.svg")),
        "hunyuan" => ("#0055e9", include_bytes!("model-icons/hunyuan.svg")),
        "stepfun" => ("#0160ff", include_bytes!("model-icons/stepfun.svg")),
        "doubao" => ("#1e37fc", include_bytes!("model-icons/doubao.svg")),
        "ernie" => ("#2932e1", include_bytes!("model-icons/ernie.svg")),
        "nemotron" => ("#74b71b", include_bytes!("model-icons/nemotron.svg")),
        "llama" => ("#0082fb", include_bytes!("model-icons/llama.svg")),
        "mistral" => ("#fa500f", include_bytes!("model-icons/mistral.svg")),
        "gemma" => ("#446eff", include_bytes!("model-icons/gemma.svg")),
        "gemini" => ("#3186ff", include_bytes!("model-icons/gemini.svg")),
        "phi" => ("#00a4ef", include_bytes!("model-icons/phi.svg")),
        "command" => ("#39594d", include_bytes!("model-icons/command.svg")),
        "falcon" => ("#6400ff", include_bytes!("model-icons/falcon.svg")),
        "solar" => ("#805dfa", include_bytes!("model-icons/solar.svg")),
        "olmo" => ("#f0529c", include_bytes!("model-icons/olmo.svg")),
        "dbrx" => ("#ee3d2c", include_bytes!("model-icons/dbrx.svg")),
        "arctic" => ("#249edc", include_bytes!("model-icons/arctic.svg")),
        "gpt" => ("#10a37f", include_bytes!("model-icons/gpt.svg")),
        "claude" => ("#d97757", include_bytes!("model-icons/claude.svg")),
        "grok" => ("#111827", include_bytes!("model-icons/grok.svg")),
        "huggingface" => ("#ffd21e", include_bytes!("model-icons/huggingface.svg")),
        "vllm" => ("#3b6ef6", include_bytes!("model-icons/vllm.svg")),
        "ollama" => ("#111827", include_bytes!("model-icons/ollama.svg")),
        _ => ("#64748b", include_bytes!("model-icons/generic.svg")),
    };
    format!(
        r#"<span class="model-avatar" style="--family-color:{accent}" aria-hidden="true"><img alt="" src="data:image/svg+xml;base64,{}"></span>"#,
        STANDARD.encode(svg)
    )
}

#[test]
fn model_avatar_uses_local_assets_and_falls_back_for_unknown_keys() {
    assert_ne!(model_avatar("qwen"), model_avatar("deepseek"));
    assert_eq!(model_avatar("unlisted"), model_avatar("generic"));
    assert!(!model_avatar("bad<script>").contains("<script>"));
}

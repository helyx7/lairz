#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    LlamaCpp,
    Transformers,
    VLLM,
}

impl Backend {
    pub fn tag(&self) -> &'static str {
        match self {
            Backend::LlamaCpp => "llama.cpp",
            Backend::Transformers => "transformers",
            Backend::VLLM => "vLLM",
        }
    }
}

#[derive(Clone)]
pub struct Model {
    pub name: String,
    pub label: String,
    pub size: String,
    pub backend: Backend,
    pub path: String,
    pub mmproj: Option<String>,
    pub port: u16,
    pub threads: u32,
    /// systemd --user unit that serves this model, if any
    pub unit: Option<String>,
    /// extra note shown in the menu, e.g. a feasibility warning
    pub note: Option<String>,
}

pub fn registry() -> Vec<Model> {
    let home = dirs::home_dir()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "/home/user".into());
    vec![
        Model {
            name: "qwen3.6-35b-abl".into(),
            label: "Qwen3.6 35B-A3B abliterated".into(),
            size: "Q4_K, ~21 GB".into(),
            backend: Backend::LlamaCpp,
            path: format!(
                "{home}/models/Huihui-Qwen3.6-35B-A3B/Huihui-Qwen3.6-35B-A3B-abliterated-ggml-model-Q4_K.gguf"
            ),
            mmproj: Some(format!(
                "{home}/models/Huihui-Qwen3.6-35B-A3B/mmproj-model-f16.gguf"
            )),
            port: 8081,
            threads: 16,
            unit: Some("llama-server-35b.service".into()),
            note: None,
        },
        Model {
            name: "qwen3.5-4b-unc".into(),
            label: "Qwen3.5 4B uncensored".into(),
            size: "Q4_K_M, ~2.7 GB".into(),
            backend: Backend::LlamaCpp,
            path: format!(
                "{home}/models/Qwen3.5-4B-Uncensored-HauhauCS-Aggressive-Q4_K_M.gguf"
            ),
            mmproj: Some(format!(
                "{home}/models/mmproj-Qwen3.5-4B-Uncensored-HauhauCS-Aggressive-BF16.gguf"
            )),
            port: 8080,
            threads: 8,
            unit: Some("llama-server.service".into()),
            note: None,
        },
        Model {
            name: "inkling-2-mini-base".into(),
            label: "Inkling-2-Mini (base)".into(),
            size: "~19 GB safetensors".into(),
            backend: Backend::Transformers,
            path: format!("{home}/inkling-2-mini-base"),
            mmproj: None,
            port: 8090,
            threads: 16,
            unit: None,
            note: Some("custom arch inkling2_loop; loads with transformers 5.25.0.dev0".into()),
        },
        Model {
            name: "inkling-2-mini-uncensored".into(),
            label: "Inkling-2-Mini (uncensored, LoRA-tuned)".into(),
            size: "~19 GB safetensors + uncensored weights".into(),
            backend: Backend::VLLM,
            path: format!("{home}/inkling-2-mini-uncensored"),
            mmproj: None,
            port: 8091,
            threads: 16,
            unit: None,
            note: Some("NVFP4 quantized; uses base safetensors; LoRA-tuned uncensored; vLLM backend".into()),
        },
    ]
}

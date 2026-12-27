use crate::config::derive_provider;
use crate::types::{Config, FallbackModel};

#[derive(Clone)]
pub(crate) struct Target {
    pub config: Config,
    pub model: String,
    pub label: String,
}

fn fallback_config(base: &Config, f: &FallbackModel) -> Config {
    let mut cfg = base.clone();
    cfg.base_url = f.base_url.clone();
    cfg.api_key = f.api_key.clone().unwrap_or_default();
    cfg.headers = f.headers.clone();
    cfg.credential = f.credential.clone();
    cfg.provider = f.provider.clone();
    cfg
}

fn target_from_fallback(base: &Config, f: &FallbackModel) -> Target {
    let provider = derive_provider(&f.base_url, f.provider.as_deref());
    Target {
        config: fallback_config(base, f),
        model: f.model.clone(),
        label: format!("{}/{}", provider, f.model),
    }
}

pub(crate) fn chain(config: &Config, model: &str) -> Vec<Target> {
    let primary_provider = derive_provider(&config.base_url, config.provider.as_deref());
    let primary = Target {
        config: config.clone(),
        model: model.to_string(),
        label: format!("{}/{}", primary_provider, model),
    };
    let fallbacks: Vec<Target> = config.fallback_models.iter()
        .map(|f| target_from_fallback(config, f))
        .collect();
    let promoted = if model != config.model {
        fallbacks.iter().position(|t| t.model == model)
    } else {
        None
    };
    match promoted {
        Some(idx) => {
            let chosen = fallbacks[idx].clone();
            let mut out = vec![chosen];
            out.push(primary);
            out.extend(fallbacks.into_iter().enumerate()
                .filter(|(i, _)| *i != idx)
                .map(|(_, t)| t));
            out
        }
        None => {
            let mut out = vec![primary];
            out.extend(fallbacks);
            out
        }
    }
}

pub(crate) fn primary(config: &Config, model: &str) -> Target {
    chain(config, model).into_iter().next().unwrap_or_else(|| {
        let provider = derive_provider(&config.base_url, config.provider.as_deref());
        Target {
            config: config.clone(),
            model: model.to_string(),
            label: format!("{}/{}", provider, model),
        }
    })
}

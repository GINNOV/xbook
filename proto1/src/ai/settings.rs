use super::*;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Planning,
    Comments,
    Transcript,
    Vision,
    Writing,
    Review,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    pub default: Route,
    pub roles: BTreeMap<Role, Route>,
    pub learning: Learning,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Route {
    pub backend: Option<AiBackend>,
    pub model: Option<String>,
    pub vision: Option<bool>,
    pub context_tokens: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Learning {
    knowledge_level: String,
    explanations: String,
    examples: String,
    troubleshooting: String,
    visuals: String,
}

impl Default for Learning {
    fn default() -> Self {
        Self {
            knowledge_level: "beginner".into(),
            explanations: "define new terms".into(),
            examples: "worked example".into(),
            troubleshooting: "common mistakes".into(),
            visuals: "show key steps".into(),
        }
    }
}

impl Settings {
    pub fn read(store: impl std::io::Read) -> Result<Self> {
        let settings: Self = serde_json::from_reader(store)?;
        if let Some(name) = &settings.profile {
            crate::profile::parse(name)?;
        }
        for route in settings.roles.values().chain([&settings.default]) {
            if let Some(model) = &route.model {
                ensure!(
                    (1..=128).contains(&model.len())
                        && model.as_bytes()[0].is_ascii_alphanumeric()
                        && model
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"-_.:/".contains(&b)),
                    "Invalid model ID"
                );
            }
        }
        ensure!(
            serde_json::to_vec(&settings.learning)?.len() <= 4096,
            "Learning preferences too long"
        );
        Ok(settings)
    }

    pub fn split_analysis(&self) -> bool {
        self.roles.contains_key(&Role::Transcript) || self.roles.contains_key(&Role::Comments)
    }

    pub fn route(&self, role: Role, fallback: AiBackend) -> Result<(AiBackend, &Route)> {
        let route = self.roles.get(&role).unwrap_or(&self.default);
        let backend = route.backend.unwrap_or(fallback);
        ensure!(
            backend != AiBackend::Gemini,
            "Gemini CLI lacks a tool-free mode here. Choose Codex or Claude"
        );
        if role == Role::Vision {
            ensure!(
                backend == AiBackend::Codex && route.vision.unwrap_or(route.model.is_none()),
                "Vision requires Codex with image support. Declare vision for a named image model"
            );
        }
        Ok((backend, route))
    }
}

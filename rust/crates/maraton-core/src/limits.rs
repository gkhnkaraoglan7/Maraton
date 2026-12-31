/// Agent Loop sınırları. Değerler tek yerde toplanır; döngü sabitleri buradan okunur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgentLimits {
    pub max_turns: u32,
    pub task_timeout_ms: u64,
    pub model_timeout_ms: u64,
    pub max_repeated_decisions: u32,
}

impl Default for AgentLimits {
    fn default() -> Self {
        Self {
            max_turns: 8,
            task_timeout_ms: 240_000,
            model_timeout_ms: 120_000,
            max_repeated_decisions: 2,
        }
    }
}

impl AgentLimits {
    pub fn validate(self) -> Result<Self, String> {
        if self.max_turns == 0 {
            return Err("max_turns pozitif olmalıdır".into());
        }
        if self.task_timeout_ms == 0 {
            return Err("task_timeout_ms pozitif olmalıdır".into());
        }
        if self.model_timeout_ms == 0 {
            return Err("model_timeout_ms pozitif olmalıdır".into());
        }
        if self.max_repeated_decisions == 0 {
            return Err("max_repeated_decisions pozitif olmalıdır".into());
        }
        Ok(self)
    }
}

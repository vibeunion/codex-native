use crate::types::ImageAttachment;
use anyhow::Result;
use async_trait::async_trait;
use serde_json::Value;
use std::sync::Arc;

#[derive(Debug, Clone, Default)]
pub struct ToolExecutionOutput {
    pub text: String,
    pub images: Vec<ImageAttachment>,
}

impl ToolExecutionOutput {
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            images: Vec::new(),
        }
    }

    pub fn with_images(text: impl Into<String>, images: Vec<ImageAttachment>) -> Self {
        Self {
            text: text.into(),
            images,
        }
    }
}

#[async_trait]
pub trait Tool: Send + Sync {
    fn name(&self) -> &str;
    fn description(&self) -> &str;
    fn parameters_schema(&self) -> Value;
    async fn execute(&self, arguments: Value) -> Result<String>;
    async fn execute_rich(&self, arguments: Value) -> Result<ToolExecutionOutput> {
        Ok(ToolExecutionOutput::text(self.execute(arguments).await?))
    }
    async fn execute_streaming(
        &self,
        arguments: Value,
        _stream_tx: Option<tokio::sync::mpsc::Sender<String>>,
    ) -> Result<ToolExecutionOutput> {
        self.execute_rich(arguments).await
    }
}

#[derive(Default, Clone)]
pub struct ToolRegistry {
    tools: Vec<Arc<dyn Tool>>,
}

impl ToolRegistry {
    pub fn new() -> Self {
        Self { tools: Vec::new() }
    }

    pub fn register(&mut self, tool: Arc<dyn Tool>) {
        self.tools.retain(|existing| existing.name() != tool.name());
        self.tools.push(tool);
    }

    pub fn remove(&mut self, name: &str) -> bool {
        let before = self.tools.len();
        self.tools.retain(|existing| existing.name() != name);
        self.tools.len() != before
    }

    pub fn retain<F>(&mut self, f: F)
    where
        F: FnMut(&Arc<dyn Tool>) -> bool,
    {
        self.tools.retain(f);
    }

    pub fn get(&self, name: &str) -> Option<Arc<dyn Tool>> {
        self.tools.iter().find(|t| t.name() == name).cloned()
    }

    pub fn iter_tools(&self) -> &[Arc<dyn Tool>] {
        &self.tools
    }

    pub fn to_schema_json(&self) -> Value {
        let tools: Vec<Value> = self
            .tools
            .iter()
            .map(|t| {
                serde_json::json!({
                    "type": "function",
                    "function": {
                        "name": t.name(),
                        "description": t.description(),
                        "parameters": t.parameters_schema(),
                    }
                })
            })
            .collect();
        Value::Array(tools)
    }
}

use crate::tools::Tool;
use anyhow::Result;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::{mpsc, oneshot};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserQuestionOption {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserQuestionItem {
    pub question: String,
    #[serde(default)]
    pub options: Vec<UserQuestionOption>,
    #[serde(default)]
    pub multi_select: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct UserQuestionResponse {
    pub answers: Vec<Vec<String>>,
    #[serde(default)]
    pub cancelled: bool,
}

pub struct UserQuestionRequest {
    pub id: String,
    pub questions: Vec<UserQuestionItem>,
    pub answer_tx: oneshot::Sender<UserQuestionResponse>,
}

#[derive(Default)]
pub struct AskUserQuestionTool {
    handler: Option<mpsc::UnboundedSender<UserQuestionRequest>>,
}

impl AskUserQuestionTool {
    pub fn new() -> Self {
        Self { handler: None }
    }

    pub fn with_handler(handler: mpsc::UnboundedSender<UserQuestionRequest>) -> Self {
        Self {
            handler: Some(handler),
        }
    }
}

#[async_trait]
impl Tool for AskUserQuestionTool {
    fn name(&self) -> &str {
        "ask_user_question"
    }

    fn description(&self) -> &str {
        "Ask the user 1-3 structured single-select or multi-select clarification questions when requirements or design choices are ambiguous."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "questions": {
                    "type": "array",
                    "minItems": 1,
                    "maxItems": 4,
                    "items": {
                        "type": "object",
                        "properties": {
                            "question": {
                                "type": "string",
                                "description": "Clear question text for the user."
                            },
                            "multi_select": {
                                "type": "boolean",
                                "default": false,
                                "description": "Whether multiple options may be selected."
                            },
                            "options": {
                                "type": "array",
                                "minItems": 2,
                                "items": {
                                    "type": "object",
                                    "properties": {
                                        "label": { "type": "string" },
                                        "description": { "type": "string" }
                                    },
                                    "required": ["label"]
                                }
                            }
                        },
                        "required": ["question", "options"]
                    }
                }
            },
            "required": ["questions"]
        })
    }

    async fn execute(&self, arguments: Value) -> Result<String> {
        let raw_questions = arguments
            .get("questions")
            .ok_or_else(|| anyhow::anyhow!("Missing 'questions' argument"))?
            .clone();
        let questions: Vec<UserQuestionItem> = serde_json::from_value(raw_questions)
            .map_err(|err| anyhow::anyhow!("Invalid 'questions' payload: {err}"))?;
        anyhow::ensure!(!questions.is_empty(), "'questions' must not be empty");

        let Some(handler) = &self.handler else {
            return Ok(serde_json::to_string_pretty(&json!({
                "status": "no_interactive_ui",
                "message": "No interactive question UI is attached; summarize the options concisely in your message and ask the user directly.",
                "questions": questions,
            }))?);
        };

        let request_id = format!(
            "uq-{:x}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        let (answer_tx, answer_rx) = oneshot::channel();
        handler
            .send(UserQuestionRequest {
                id: request_id.clone(),
                questions: questions.clone(),
                answer_tx,
            })
            .map_err(|_| anyhow::anyhow!("User question handler channel closed"))?;

        let response = answer_rx
            .await
            .map_err(|_| anyhow::anyhow!("User question request was dropped"))?;
        if response.cancelled {
            return Ok(serde_json::to_string_pretty(&json!({
                "status": "cancelled",
                "request_id": request_id,
                "answers": []
            }))?);
        }

        let pairs: Vec<Value> = questions
            .iter()
            .enumerate()
            .map(|(idx, item)| {
                let selected = response.answers.get(idx).cloned().unwrap_or_default();
                json!({
                    "question": item.question,
                    "selected": selected,
                })
            })
            .collect();

        Ok(serde_json::to_string_pretty(&json!({
            "status": "answered",
            "request_id": request_id,
            "responses": pairs,
        }))?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn ask_user_question_dispatches_and_returns_answers() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let tool = AskUserQuestionTool::with_handler(tx);

        let responder = tokio::spawn(async move {
            let req = rx.recv().await.expect("question request");
            assert_eq!(req.questions.len(), 1);
            assert_eq!(req.questions[0].options.len(), 2);
            let _ = req.answer_tx.send(UserQuestionResponse {
                answers: vec![vec!["PostgreSQL".into()]],
                cancelled: false,
            });
        });

        let out = tool
            .execute(json!({
                "questions": [{
                    "question": "Which database?",
                    "options": [
                        { "label": "PostgreSQL", "description": "ACID relational" },
                        { "label": "SQLite", "description": "Embedded file DB" }
                    ]
                }]
            }))
            .await
            .unwrap();
        responder.await.unwrap();
        assert!(out.contains("\"status\": \"answered\""));
        assert!(out.contains("PostgreSQL"));
    }

    #[tokio::test]
    async fn ask_user_question_handles_cancellation_and_no_ui_fallback() {
        let fallback_tool = AskUserQuestionTool::new();
        let fb = fallback_tool
            .execute(json!({
                "questions": [{
                    "question": "Pick one",
                    "options": [{ "label": "A" }, { "label": "B" }]
                }]
            }))
            .await
            .unwrap();
        assert!(fb.contains("no_interactive_ui"));

        let (tx, mut rx) = mpsc::unbounded_channel();
        let tool = AskUserQuestionTool::with_handler(tx);
        tokio::spawn(async move {
            if let Some(req) = rx.recv().await {
                let _ = req.answer_tx.send(UserQuestionResponse {
                    answers: Vec::new(),
                    cancelled: true,
                });
            }
        });
        let cancelled = tool
            .execute(json!({
                "questions": [{
                    "question": "Pick one",
                    "options": [{ "label": "A" }, { "label": "B" }]
                }]
            }))
            .await
            .unwrap();
        assert!(cancelled.contains("\"status\": \"cancelled\""));
    }
}

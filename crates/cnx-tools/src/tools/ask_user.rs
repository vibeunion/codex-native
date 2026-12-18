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
    #[serde(default)]
    pub non_blocking: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_assumption: Option<String>,
}

impl UserQuestionItem {
    pub fn resolved_assumption(&self) -> String {
        self.default_assumption
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| self.options.first().map(|opt| opt.label.clone()))
            .unwrap_or_else(|| "Proceed with reasonable default".to_string())
    }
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

impl UserQuestionRequest {
    pub fn is_non_blocking(&self) -> bool {
        !self.questions.is_empty() && self.questions.iter().all(|q| q.non_blocking)
    }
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
        "Ask the user 1-3 structured single-select or multi-select clarification questions. Set non_blocking=true with default_assumption when a safe reversible default exists so execution continues while pinning an inline override bar in the UI."
    }

    fn parameters_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "non_blocking": {
                    "type": "boolean",
                    "default": false,
                    "description": "When true, pin the clarification inline for asynchronous user override and continue immediately using default_assumption."
                },
                "default_assumption": {
                    "type": "string",
                    "description": "Default choice or assumption applied immediately when non_blocking is true."
                },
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
                            "non_blocking": {
                                "type": "boolean",
                                "default": false,
                                "description": "Whether this question should proceed immediately with default_assumption while remaining pinned in the UI."
                            },
                            "default_assumption": {
                                "type": "string",
                                "description": "Default option label or assumption used when non_blocking is true."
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
        let top_non_blocking = arguments
            .get("non_blocking")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let top_assumption = arguments
            .get("default_assumption")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let raw_questions = arguments
            .get("questions")
            .ok_or_else(|| anyhow::anyhow!("Missing 'questions' argument"))?
            .clone();
        let mut questions: Vec<UserQuestionItem> = serde_json::from_value(raw_questions)
            .map_err(|err| anyhow::anyhow!("Invalid 'questions' payload: {err}"))?;
        anyhow::ensure!(!questions.is_empty(), "'questions' must not be empty");

        for q in &mut questions {
            if top_non_blocking {
                q.non_blocking = true;
            }
            if q.default_assumption.is_none() {
                q.default_assumption = top_assumption.clone();
            }
        }
        let all_non_blocking = questions.iter().all(|q| q.non_blocking);

        let request_id = format!(
            "uq-{:x}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );

        if all_non_blocking {
            if let Some(handler) = &self.handler {
                let (answer_tx, _answer_rx) = oneshot::channel();
                let _ = handler.send(UserQuestionRequest {
                    id: request_id.clone(),
                    questions: questions.clone(),
                    answer_tx,
                });
            }
            let assumed: Vec<Value> = questions
                .iter()
                .map(|item| {
                    json!({
                        "question": item.question,
                        "assumed": item.resolved_assumption(),
                    })
                })
                .collect();
            return Ok(serde_json::to_string_pretty(&json!({
                "status": "assumed_and_continuing",
                "request_id": request_id,
                "message": "Clarification pinned inline for the user; continue execution under the stated assumptions unless steered otherwise.",
                "assumptions": assumed,
            }))?);
        }

        let Some(handler) = &self.handler else {
            return Ok(serde_json::to_string_pretty(&json!({
                "status": "no_interactive_ui",
                "message": "No interactive question UI is attached; summarize the options concisely in your message and ask the user directly.",
                "questions": questions,
            }))?);
        };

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
            assert!(!req.is_non_blocking());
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
    async fn ask_user_question_non_blocking_returns_immediately_with_default_assumption() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let tool = AskUserQuestionTool::with_handler(tx);

        let out = tool
            .execute(json!({
                "non_blocking": true,
                "default_assumption": "SQLite",
                "questions": [{
                    "question": "Which storage backend should we scaffold first?",
                    "options": [
                        { "label": "SQLite" },
                        { "label": "PostgreSQL" }
                    ]
                }]
            }))
            .await
            .unwrap();
        assert!(out.contains("\"status\": \"assumed_and_continuing\""));
        assert!(out.contains("SQLite"));

        let received = rx.recv().await.expect("UI receives inline clarification");
        assert!(received.is_non_blocking());
        assert_eq!(received.questions[0].resolved_assumption(), "SQLite");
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

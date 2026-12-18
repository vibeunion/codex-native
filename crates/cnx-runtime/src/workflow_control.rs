//! Runtime-only controls. Registration lifetime is owned by the workflow future.
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use tokio::sync::{mpsc, watch};

type NodeControlEntry = (watch::Sender<bool>, mpsc::UnboundedSender<String>);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkflowRuntimeAmendment {
    pub max_concurrency: usize,
    pub model_tier_override: Option<String>,
}

impl Default for WorkflowRuntimeAmendment {
    fn default() -> Self {
        Self {
            max_concurrency: 5,
            model_tier_override: None,
        }
    }
}

#[derive(Clone, Default)]
pub struct WorkflowControls {
    workflows: Arc<Mutex<HashMap<String, watch::Sender<bool>>>>,
    nodes: Arc<Mutex<HashMap<(String, String), NodeControlEntry>>>,
    amendments: Arc<Mutex<HashMap<String, watch::Sender<WorkflowRuntimeAmendment>>>>,
}

impl WorkflowControls {
    /// None means this executor no longer owns an active workflow with this ID.
    pub fn stopping(&self, id: &str) -> Option<bool> {
        self.workflows
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .map(|sender| *sender.borrow())
    }

    pub fn stop(&self, id: &str) -> bool {
        let controls = self.workflows.lock().unwrap_or_else(|e| e.into_inner());
        let Some(sender) = controls.get(id) else {
            return false;
        };
        sender.send_if_modified(|stopping| {
            if *stopping {
                return false;
            }
            *stopping = true;
            true
        })
    }

    pub fn stop_node(&self, workflow_id: &str, node_id: &str) -> bool {
        let controls = self.nodes.lock().unwrap_or_else(|e| e.into_inner());
        let Some((cancel_tx, _)) = controls.get(&(workflow_id.to_string(), node_id.to_string()))
        else {
            return false;
        };
        cancel_tx.send_if_modified(|stopping| {
            if *stopping {
                return false;
            }
            *stopping = true;
            true
        })
    }

    pub fn stop_all(&self) -> usize {
        let mut stopped = 0usize;
        {
            let controls = self.workflows.lock().unwrap_or_else(|e| e.into_inner());
            for sender in controls.values() {
                if sender.send_if_modified(|s| {
                    if *s {
                        false
                    } else {
                        *s = true;
                        true
                    }
                }) {
                    stopped += 1;
                }
            }
        }
        {
            let nodes = self.nodes.lock().unwrap_or_else(|e| e.into_inner());
            for (cancel_tx, _) in nodes.values() {
                if cancel_tx.send_if_modified(|s| {
                    if *s {
                        false
                    } else {
                        *s = true;
                        true
                    }
                }) {
                    stopped += 1;
                }
            }
        }
        stopped
    }

    pub fn steer_node(&self, workflow_id: &str, node_id: &str, instruction: String) -> bool {
        let trimmed = instruction.trim();
        if trimmed.is_empty() {
            return false;
        }
        let controls = self.nodes.lock().unwrap_or_else(|e| e.into_inner());
        let Some((_, steer_tx)) = controls.get(&(workflow_id.to_string(), node_id.to_string()))
        else {
            return false;
        };
        steer_tx.send(trimmed.to_string()).is_ok()
    }

    pub fn amendment(&self, id: &str) -> Option<WorkflowRuntimeAmendment> {
        self.amendments
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .map(|tx| tx.borrow().clone())
    }

    pub fn amend(&self, id: &str, mut amendment: WorkflowRuntimeAmendment) -> bool {
        amendment.max_concurrency = amendment.max_concurrency.clamp(1, 5);
        amendment.model_tier_override = amendment
            .model_tier_override
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| matches!(s.as_str(), "fast" | "strong"));
        let amendments = self.amendments.lock().unwrap_or_else(|e| e.into_inner());
        let Some(tx) = amendments.get(id) else {
            return false;
        };
        let _ = tx.send_replace(amendment);
        true
    }

    pub(crate) fn register(&self, id: String) -> (Registration, watch::Receiver<bool>) {
        let (sender, receiver) = watch::channel(false);
        let (amend_tx, _amend_rx) = watch::channel(WorkflowRuntimeAmendment::default());
        self.workflows
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id.clone(), sender);
        self.amendments
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id.clone(), amend_tx);
        (
            Registration {
                id,
                controls: self.clone(),
            },
            receiver,
        )
    }

    pub(crate) fn register_node(
        &self,
        workflow_id: String,
        node_id: String,
    ) -> (
        NodeRegistration,
        watch::Receiver<bool>,
        mpsc::UnboundedReceiver<String>,
    ) {
        let (cancel_tx, cancel_rx) = watch::channel(false);
        let (steer_tx, steer_rx) = mpsc::unbounded_channel();
        self.nodes.lock().unwrap_or_else(|e| e.into_inner()).insert(
            (workflow_id.clone(), node_id.clone()),
            (cancel_tx, steer_tx),
        );
        (
            NodeRegistration {
                workflow_id,
                node_id,
                controls: self.clone(),
            },
            cancel_rx,
            steer_rx,
        )
    }
}

pub(crate) struct Registration {
    id: String,
    controls: WorkflowControls,
}
impl Drop for Registration {
    fn drop(&mut self) {
        self.controls
            .workflows
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.id);
        self.controls
            .amendments
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.id);
    }
}

pub(crate) struct NodeRegistration {
    workflow_id: String,
    node_id: String,
    controls: WorkflowControls,
}
impl Drop for NodeRegistration {
    fn drop(&mut self) {
        self.controls
            .nodes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&(self.workflow_id.clone(), self.node_id.clone()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stops_are_scoped_idempotent_and_removed_on_drop() {
        let controls = WorkflowControls::default();
        let (a, rx) = controls.register("a".into());
        let (_b, other) = controls.register("b".into());
        assert!(controls.stop("a"));
        assert!(!controls.stop("a"));
        assert!(*rx.borrow());
        assert!(!*other.borrow());
        drop(a);
        assert_eq!(controls.stopping("a"), None);
        assert!(!controls.stop("a"));
    }

    #[test]
    fn node_controls_support_steer_and_stop() {
        let controls = WorkflowControls::default();
        let (reg, cancel_rx, mut steer_rx) = controls.register_node("wf1".into(), "agent-0".into());
        assert!(controls.steer_node("wf1", "agent-0", "focus on tests".into()));
        assert_eq!(steer_rx.try_recv().unwrap(), "focus on tests");
        assert!(controls.stop_node("wf1", "agent-0"));
        assert!(*cancel_rx.borrow());
        drop(reg);
        assert!(!controls.stop_node("wf1", "agent-0"));
    }

    #[test]
    fn workflow_runtime_amendments_roundtrip_and_cleanup_on_drop() {
        let controls = WorkflowControls::default();
        let (reg, _rx) = controls.register("wf-amend".into());
        assert_eq!(
            controls.amendment("wf-amend"),
            Some(WorkflowRuntimeAmendment::default())
        );
        assert!(controls.amend(
            "wf-amend",
            WorkflowRuntimeAmendment {
                max_concurrency: 2,
                model_tier_override: Some("strong".into()),
            }
        ));
        assert_eq!(
            controls.amendment("wf-amend"),
            Some(WorkflowRuntimeAmendment {
                max_concurrency: 2,
                model_tier_override: Some("strong".into()),
            })
        );
        drop(reg);
        assert_eq!(controls.amendment("wf-amend"), None);
    }
}

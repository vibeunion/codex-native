//! Pure-Rust Linux system tray using StatusNotifierItem (KDE/GNOME AppIndicator) over D-Bus.
//!
//! Runs as a hidden helper process (`codex-native --linux-tray-helper`) spawned by
//! `native_tray`, speaking the same JSON-lines stdin/stdout protocol as the macOS and
//! Windows tray helpers. It replaces the old PyGObject/GTK Python helper.

use anyhow::{Context, Result};
use serde_json::json;
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use zbus::zvariant::Type;
use zbus::{interface, Connection, OwnedObjectPath, OwnedVariant, Structure, Variant};

const SNI_PATH: &str = "/StatusNotifierItem";
const MENU_PATH: &str = "/MenuBar";
const SNI_INTERFACE: &str = "org.kde.StatusNotifierItem";
const MENU_INTERFACE: &str = "com.canonical.dbusmenu";
const WATCHER_SERVICE: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const WATCHER_INTERFACE: &str = "org.kde.StatusNotifierWatcher";

const MENU_STATUS_ID: i32 = 2;
const MENU_SHOW_ID: i32 = 4;
const MENU_QUICK_ASK_ID: i32 = 5;
const MENU_APPROVALS_ID: i32 = 6;
const MENU_VOICE_ID: i32 = 7;
const MENU_QUIT_ID: i32 = 9;

type IconPixmap = Vec<(i32, i32, Vec<u8>)>;
type ToolTip = (String, IconPixmap, String, String);

#[derive(Default)]
struct TrayStatus {
    running: usize,
    pending_approvals: usize,
}

impl TrayStatus {
    fn title(&self) -> String {
        if self.pending_approvals > 0 {
            format!(
                "Running: {} · Approvals: {}",
                self.running, self.pending_approvals
            )
        } else if self.running > 0 {
            format!("Running threads: {}", self.running)
        } else {
            "Codex Native · Idle".to_string()
        }
    }
}

struct SharedTray {
    status: Mutex<TrayStatus>,
    revision: AtomicU32,
}

impl SharedTray {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            status: Mutex::new(TrayStatus::default()),
            revision: AtomicU32::new(1),
        })
    }

    fn title(&self) -> String {
        self.status
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .title()
    }

    fn update_from_json(&self, line: &str) -> bool {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            return false;
        };
        let running = value
            .get("running")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0) as usize;
        let pending_approvals = value
            .get("pending_approvals")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0) as usize;
        let mut status = self.status.lock().unwrap_or_else(|err| err.into_inner());
        let changed = status.running != running || status.pending_approvals != pending_approvals;
        status.running = running;
        status.pending_approvals = pending_approvals;
        if changed {
            self.revision.fetch_add(1, Ordering::Release);
        }
        changed
    }
}

fn emit_action(action: &str) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{}", json!({ "action": action }));
    let _ = out.flush();
}

#[derive(Clone, Debug, serde::Serialize, Type)]
#[zvariant(crate = "zbus::zvariant")]
struct MenuNode {
    id: i32,
    properties: HashMap<String, Variant<'static>>,
    children: Vec<Variant<'static>>,
}

fn string_value(value: impl Into<String>) -> Variant<'static> {
    Variant::from(value.into())
}

fn props(pairs: Vec<(&str, Variant<'static>)>) -> HashMap<String, Variant<'static>> {
    pairs
        .into_iter()
        .map(|(key, value)| (key.to_string(), value))
        .collect()
}

fn menu_node(
    id: i32,
    properties: HashMap<String, Variant<'static>>,
    children: Vec<MenuNode>,
) -> MenuNode {
    let children = children
        .into_iter()
        .map(|node| Variant::new(node.into_value()))
        .collect();
    MenuNode {
        id,
        properties,
        children,
    }
}

impl MenuNode {
    fn into_value(self) -> Variant<'static> {
        let mut builder = Structure::builder();
        builder.push_value(Variant::I32(self.id));
        builder.push_value(Variant::from(self.properties));
        builder.push_value(Variant::from(self.children));
        Variant::Structure(
            builder
                .build()
                .expect("DBusMenu node with three fields must build"),
        )
    }
}

fn menu_parts(tray: &SharedTray) -> (MenuNode, Vec<MenuNode>) {
    let status_node = MenuNode {
        id: MENU_STATUS_ID,
        properties: props(vec![
            ("label", string_value(tray.title())),
            ("enabled", Variant::Bool(false)),
            ("visible", Variant::Bool(true)),
            ("type", string_value("standard")),
        ]),
        children: Vec::new(),
    };
    let separator = |id: i32| MenuNode {
        id,
        properties: props(vec![
            ("type", string_value("separator")),
            ("visible", Variant::Bool(true)),
        ]),
        children: Vec::new(),
    };
    let action = |id: i32, label: &str| MenuNode {
        id,
        properties: props(vec![
            ("label", string_value(label)),
            ("enabled", Variant::Bool(true)),
            ("visible", Variant::Bool(true)),
            ("type", string_value("standard")),
        ]),
        children: Vec::new(),
    };
    let children = vec![
        status_node,
        separator(3),
        action(MENU_SHOW_ID, "Show Codex Native"),
        action(MENU_QUICK_ASK_ID, "Quick Ask"),
        action(MENU_APPROVALS_ID, "Pending Approvals"),
        action(MENU_VOICE_ID, "Voice Dictation"),
        separator(8),
        action(MENU_QUIT_ID, "Quit Companion"),
    ];
    let flat = children.clone();
    let root = menu_node(
        0,
        props(vec![
            ("children-display", string_value("submenu")),
            ("visible", Variant::Bool(true)),
        ]),
        children,
    );
    (root, flat)
}

struct StatusNotifierItem {
    tray: Arc<SharedTray>,
}

#[interface(name = "org.kde.StatusNotifierItem")]
impl StatusNotifierItem {
    #[zbus(property)]
    fn category(&self) -> String {
        "ApplicationStatus".to_string()
    }

    #[zbus(property)]
    fn id(&self) -> String {
        "codex-native".to_string()
    }

    #[zbus(property)]
    fn title(&self) -> String {
        self.tray.title()
    }

    #[zbus(property)]
    fn status(&self) -> String {
        "Active".to_string()
    }

    #[zbus(property)]
    fn window_id(&self) -> i32 {
        0
    }

    #[zbus(property)]
    fn icon_name(&self) -> String {
        "applications-development".to_string()
    }

    #[zbus(property)]
    fn icon_pixmap(&self) -> IconPixmap {
        Vec::new()
    }

    #[zbus(property)]
    fn overlay_icon_name(&self) -> String {
        String::new()
    }

    #[zbus(property)]
    fn overlay_icon_pixmap(&self) -> IconPixmap {
        Vec::new()
    }

    #[zbus(property)]
    fn attention_icon_name(&self) -> String {
        String::new()
    }

    #[zbus(property)]
    fn attention_icon_pixmap(&self) -> IconPixmap {
        Vec::new()
    }

    #[zbus(property)]
    fn attention_movie_name(&self) -> String {
        String::new()
    }

    #[zbus(property)]
    fn item_is_menu(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn menu(&self) -> OwnedObjectPath {
        OwnedObjectPath::try_from(MENU_PATH).expect("valid menu object path")
    }

    #[zbus(property)]
    fn tool_tip(&self) -> ToolTip {
        (
            "applications-development".to_string(),
            Vec::new(),
            self.tray.title(),
            "Codex Native".to_string(),
        )
    }

    fn context_menu(&self, _x: i32, _y: i32) {}

    fn activate(&self, _x: i32, _y: i32) {
        emit_action("show_main_window");
    }

    fn secondary_activate(&self, _x: i32, _y: i32) {
        emit_action("open_quick_ask");
    }

    fn scroll(&self, _delta: i32, _orientation: String) {}
}

struct TrayMenu {
    tray: Arc<SharedTray>,
}

#[interface(name = "com.canonical.dbusmenu")]
impl TrayMenu {
    #[zbus(property)]
    fn version(&self) -> u32 {
        3
    }

    #[zbus(property)]
    fn text_direction(&self) -> String {
        "ltr".to_string()
    }

    #[zbus(property)]
    fn status(&self) -> String {
        "normal".to_string()
    }

    #[zbus(property)]
    fn icon_theme_path(&self) -> Vec<String> {
        Vec::new()
    }

    fn get_layout(
        &self,
        parent_id: i32,
        recursion_depth: i32,
        _property_names: Vec<String>,
    ) -> (u32, MenuNode) {
        let revision = self.tray.revision.load(Ordering::Acquire);
        let (root, flat) = menu_parts(&self.tray);
        if parent_id == 0 {
            if recursion_depth == 0 {
                return (
                    revision,
                    MenuNode {
                        id: 0,
                        properties: root.properties,
                        children: Vec::new(),
                    },
                );
            }
            return (revision, root);
        }
        let node = flat
            .into_iter()
            .find(|node| node.id == parent_id)
            .unwrap_or(MenuNode {
                id: parent_id,
                properties: HashMap::new(),
                children: Vec::new(),
            });
        (revision, node)
    }

    fn get_group_properties(
        &self,
        ids: Vec<i32>,
        _property_names: Vec<String>,
    ) -> Vec<(i32, HashMap<String, Variant<'static>>)> {
        let (root, flat) = menu_parts(&self.tray);
        let all = std::iter::once(root).chain(flat);
        all.filter(|node| ids.is_empty() || ids.contains(&node.id))
            .map(|node| (node.id, node.properties))
            .collect()
    }

    fn get_property(&self, id: i32, name: String) -> zbus::fdo::Result<OwnedVariant> {
        let (root, flat) = menu_parts(&self.tray);
        let node = std::iter::once(root)
            .chain(flat)
            .find(|node| node.id == id)
            .ok_or_else(|| zbus::fdo::Error::UnknownObject(format!("menu id {id}")))?;
        let value = node
            .properties
            .get(&name)
            .ok_or_else(|| zbus::fdo::Error::UnknownProperty(name.clone()))?;
        OwnedVariant::try_from(value)
            .map_err(|err| zbus::fdo::Error::Failed(format!("convert property: {err}")))
    }

    fn event(&self, id: i32, event_id: String, _data: OwnedVariant, _timestamp: u32) {
        if event_id != "clicked" {
            return;
        }
        match id {
            MENU_SHOW_ID => emit_action("show_main_window"),
            MENU_QUICK_ASK_ID => emit_action("open_quick_ask"),
            MENU_APPROVALS_ID => emit_action("open_approvals"),
            MENU_VOICE_ID => emit_action("toggle_voice"),
            MENU_QUIT_ID => {
                emit_action("quit");
                std::process::exit(0);
            }
            _ => {}
        }
    }

    fn about_to_show(&self, _id: i32) -> bool {
        true
    }

    fn about_to_show_group(&self, _ids: Vec<i32>) -> (Vec<i32>, Vec<i32>) {
        (Vec::new(), Vec::new())
    }
}

async fn emit_status_changed(connection: &Connection, revision: u32) {
    let _ = connection
        .emit_signal(None::<()>, SNI_PATH, SNI_INTERFACE, "NewTitle", &())
        .await;
    let _ = connection
        .emit_signal(None::<()>, SNI_PATH, SNI_INTERFACE, "NewToolTip", &())
        .await;
    let _ = connection
        .emit_signal(
            None::<()>,
            MENU_PATH,
            MENU_INTERFACE,
            "LayoutUpdated",
            &(revision, 0_i32),
        )
        .await;
}

fn spawn_watcher_registration(connection: Connection, service_name: String) {
    tokio::spawn(async move {
        for attempt in 0..30 {
            let result = connection
                .call_method(
                    Some(WATCHER_SERVICE),
                    WATCHER_PATH,
                    Some(WATCHER_INTERFACE),
                    "RegisterStatusNotifierItem",
                    &(service_name.as_str()),
                )
                .await;
            if result.is_ok() {
                return;
            }
            if attempt + 1 < 30 {
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
    });
}

/// Runs the hidden Linux tray helper until stdin closes.
pub fn run_linux_tray_daemon() -> Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("build Linux tray Tokio runtime")?;

    rt.block_on(async move {
        let pid = std::process::id();
        let service_name = format!("org.kde.StatusNotifierItem-{pid}-1");
        let tray = SharedTray::new();
        let connection = zbus::connection::Builder::session()
            .name(service_name.clone())
            .serve_at(
                SNI_PATH,
                StatusNotifierItem {
                    tray: Arc::clone(&tray),
                },
            )
            .serve_at(
                MENU_PATH,
                TrayMenu {
                    tray: Arc::clone(&tray),
                },
            )
            .build()
            .await
            .context("build D-Bus service")?;
        spawn_watcher_registration(connection.clone(), service_name);

        let (rev_tx, mut rev_rx) = tokio::sync::mpsc::unbounded_channel::<u32>();
        let reader_tray = Arc::clone(&tray);
        std::thread::spawn(move || {
            let stdin = std::io::stdin();
            for line in stdin.lock().lines().map_while(Result::ok) {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if reader_tray.update_from_json(trimmed) {
                    let revision = reader_tray.revision.load(Ordering::Acquire);
                    let _ = rev_tx.send(revision);
                }
            }
            std::process::exit(0);
        });

        while let Some(revision) = rev_rx.recv().await {
            emit_status_changed(&connection, revision).await;
        }
        Ok(())
    })
}

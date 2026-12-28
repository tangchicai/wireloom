use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::i18n::Locale;

pub const MENU_SCHEMA_JSON: &str = include_str!("../../../ui-spec/menu_schema.json");

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MenuSchema {
    #[serde(rename = "$schema_version")]
    pub schema_version: String,
    pub baseline_commit: String,
    pub app: String,
    pub description: String,
    pub targets: Vec<String>,
    pub constraints: SchemaConstraints,
    pub layout: LayoutSpec,
    pub zones: Vec<MenuZone>,
    pub items: Vec<MenuItemSpec>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SchemaConstraints {
    pub max_nesting_depth: u32,
    pub max_items_per_group: usize,
    pub danger_items_at_tail_with_divider: bool,
    pub unique_action_id: bool,
    pub zero_idle_cpu: bool,
    pub zero_idle_disk_writes: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WindowSizePx {
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VerticalSplitSpec {
    pub top_section: String,
    pub bottom_section: String,
    pub default_top_px: f32,
    pub min_top_px: f32,
    pub max_top_px: f32,
    pub state_key: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LeftPaneSpec {
    pub default_px: f32,
    pub min_px: f32,
    pub max_px: f32,
    pub collapsible: bool,
    pub resizable: bool,
    pub state_key: String,
    pub collapsed_key: String,
    pub vertical_split: VerticalSplitSpec,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CenterStageSpec {
    pub flex: bool,
    pub min_px: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RightInspectorSpec {
    pub default_px: f32,
    pub min_px: f32,
    pub max_px: f32,
    pub collapsible: bool,
    pub resizable: bool,
    pub scrollable: bool,
    pub state_key: String,
    pub collapsed_key: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DailyWorkspaceSpec {
    pub left_pane: LeftPaneSpec,
    pub center_stage: CenterStageSpec,
    pub right_inspector: RightInspectorSpec,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ForzaWorkspaceSpec {
    pub nav_rail_visible: bool,
    pub splitter_resizable: bool,
    pub mirrorable: bool,
    pub default_ratio: f32,
    pub min_ratio: f32,
    pub max_ratio: f32,
    pub forza_min_px: f32,
    pub chat_min_px: f32,
    pub ratio_state_key: String,
    pub mirrored_state_key: String,
    pub chat_component_reuse: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LayoutSpec {
    pub window_min_px: WindowSizePx,
    pub window_default_px: WindowSizePx,
    pub nav_rail_width_px: f32,
    pub top_bar_height_px: f32,
    pub bottom_bar_height_px: f32,
    pub splitter_thickness_px: f32,
    pub persist_trigger: String,
    pub daily_workspace: DailyWorkspaceSpec,
    pub forza_workspace: ForzaWorkspaceSpec,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MenuZone {
    Nav,
    PrimaryBar,
    SecondaryMenu,
    ContextMenu,
    Overflow,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CoreIpcSpec {
    pub rpc: String,
    pub sub_action: Option<String>,
    pub proto: String,
    #[serde(default)]
    pub notes: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MenuItemSpec {
    pub id: String,
    pub label: String,
    pub label_zh: String,
    pub icon: String,
    pub zone: MenuZone,
    pub parent_id: Option<String>,
    pub group: String,
    pub order: u32,
    pub action_id: String,
    pub shortcut: Option<String>,
    pub danger: bool,
    pub visible_when: String,
    pub enabled_when: String,
    pub checked_when: Option<String>,
    pub divider_before: bool,
    pub confirm_required: bool,
    pub core_ipc: Option<CoreIpcSpec>,
}

impl MenuItemSpec {
    pub fn localized_label(&self, locale: Locale) -> &str {
        match locale {
            Locale::EnUs => &self.label,
            Locale::ZhHans => &self.label_zh,
        }
    }
}

static SCHEMA: OnceLock<MenuSchema> = OnceLock::new();

/// Returns the parsed static singleton of `ui-spec/menu_schema.json` (v1.1.0).
pub fn menu_schema() -> &'static MenuSchema {
    SCHEMA.get_or_init(|| {
        serde_json::from_str(MENU_SCHEMA_JSON).expect("ui-spec/menu_schema.json must be valid JSON")
    })
}

pub fn find_menu_item(id: &str) -> Option<&'static MenuItemSpec> {
    menu_schema().items.iter().find(|it| it.id == id)
}

pub fn menu_item_label(id: &str, locale: Locale) -> &'static str {
    find_menu_item(id)
        .map(|it| it.localized_label(locale))
        .unwrap_or("")
}

pub fn menu_items_for_parent(parent_id: &str) -> Vec<&'static MenuItemSpec> {
    let mut out: Vec<&'static MenuItemSpec> = menu_schema()
        .items
        .iter()
        .filter(|it| it.parent_id.as_deref() == Some(parent_id))
        .collect();
    out.sort_by_key(|it| it.order);
    out
}

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};

    use super::*;

    #[test]
    fn menu_schema_v1_1_0_invariants_hold() {
        let schema = menu_schema();
        assert_eq!(schema.schema_version, "1.1.0");
        assert_eq!(schema.items.len(), 109);
        assert_eq!(schema.targets.len(), 5);

        // Layout dimension checks
        assert_eq!(schema.layout.window_min_px.width, 980);
        assert_eq!(schema.layout.window_min_px.height, 640);
        assert_eq!(schema.layout.window_default_px.width, 1360);
        assert_eq!(schema.layout.window_default_px.height, 880);
        assert_eq!(schema.layout.nav_rail_width_px, 52.0);
        assert_eq!(schema.layout.top_bar_height_px, 44.0);
        assert_eq!(schema.layout.bottom_bar_height_px, 42.0);
        assert_eq!(schema.layout.splitter_thickness_px, 6.0);
        assert_eq!(schema.layout.daily_workspace.left_pane.default_px, 250.0);
        assert_eq!(
            schema.layout.daily_workspace.right_inspector.default_px,
            330.0
        );
        assert!((schema.layout.forza_workspace.default_ratio - 0.66).abs() < 1e-6);

        // 1. Unique IDs & action_ids
        let mut ids = HashSet::new();
        let mut action_ids = HashSet::new();
        let mut by_id: HashMap<&str, &MenuItemSpec> = HashMap::new();
        for item in &schema.items {
            assert!(ids.insert(item.id.as_str()), "duplicate id: {}", item.id);
            assert!(
                action_ids.insert(item.action_id.as_str()),
                "duplicate action_id: {}",
                item.action_id
            );
            assert!(!item.label.trim().is_empty(), "empty en label: {}", item.id);
            assert!(
                !item.label_zh.trim().is_empty(),
                "empty zh label: {}",
                item.id
            );
            by_id.insert(item.id.as_str(), item);
        }

        // 2. Max nesting depth <= 2
        for item in &schema.items {
            if let Some(pid) = item.parent_id.as_deref() {
                let parent = by_id
                    .get(pid)
                    .unwrap_or_else(|| panic!("missing parent_id '{pid}' for {}", item.id));
                assert!(
                    parent.parent_id.is_none(),
                    "nesting depth > 2 for {} -> {}",
                    item.id,
                    pid
                );
            }
        }

        // 3. Max items per (zone, parent_id, group) <= 7
        let mut group_counts: HashMap<(MenuZone, Option<&str>, &str), usize> = HashMap::new();
        for item in &schema.items {
            *group_counts
                .entry((item.zone, item.parent_id.as_deref(), item.group.as_str()))
                .or_insert(0) += 1;
        }
        for ((zone, parent, group), count) in group_counts {
            assert!(
                count <= schema.constraints.max_items_per_group,
                "group ({zone:?}, {parent:?}, {group}) has {count} > {} items",
                schema.constraints.max_items_per_group
            );
        }

        // 4. Danger items: 6 total, all at tail of parent menu, with divider_before & confirm_required
        let danger_items: Vec<&MenuItemSpec> =
            schema.items.iter().filter(|it| it.danger).collect();
        assert_eq!(danger_items.len(), 6, "expected 6 danger items");
        for item in danger_items {
            assert!(
                item.divider_before,
                "danger item {} missing divider_before",
                item.id
            );
            assert!(
                item.confirm_required,
                "danger item {} missing confirm_required",
                item.id
            );
            assert_eq!(item.group, "danger", "danger item {} wrong group", item.id);
            let pid = item
                .parent_id
                .as_deref()
                .expect("danger item must belong to a parent menu");
            let max_order = schema
                .items
                .iter()
                .filter(|other| other.parent_id.as_deref() == Some(pid))
                .map(|other| other.order)
                .max()
                .unwrap_or(0);
            assert_eq!(
                item.order, max_order,
                "danger item {} must be at tail of parent {pid}",
                item.id
            );
        }

        // 5. Core RPC coverage: 29 distinct RPCs, 60 mapped endpoints
        let mut rpcs = HashSet::new();
        let mut endpoints = 0usize;
        for item in &schema.items {
            if let Some(ipc) = &item.core_ipc {
                rpcs.insert(ipc.rpc.as_str());
                endpoints += 1;
            }
        }
        assert_eq!(rpcs.len(), 29, "expected all 29 Core RPCs mapped");
        assert_eq!(endpoints, 60, "expected 60 mapped Core endpoints");
    }
}

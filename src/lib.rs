//! Xaero's Minimap style minimap for Horizon / NCLR (Rust/WASM).
//!
//! Built on the engine's native `minimap` hook (real terrain image, player arrow,
//! north marker), with a HUD overlay for waypoints, entity radar, coordinates and
//! biome; a full-screen world map; and a Chinese menu with automatic saving.

use std::sync::{Mutex, MutexGuard};

use mod_api::{
    ClientChatEvent, ClientHost, ClientTickPostEvent, ClientTickPreEvent, ConfigPath, Corner,
    Flow, GuiEntity, GuiEntityLook, GuiEntityView, GuiRenderPostEvent, GuiVertex, Heightmap, Hooks,
    Identifier, ItemKey, KeyMappingPreEvent, KeyRegistration, Minimap, MinimapEvent,
    MouseButtonPreEvent, NearbyEntity, Registrar, RegistrationContext, ScreenRenderPostEvent,
    SettingSpec, TouchInputEvent,
};

const MOD_ID: &str = "xminimap";
const SETTINGS_KEY: &str = "settings";
const SETTINGS_FILE: &str = "config/xminimap/settings.txt";

const SIZES: [f32; 4] = [64.0, 96.0, 128.0, 160.0];
const SIZE_NAMES: [&str; 4] = ["小 64", "中 96", "大 128", "特大 160"];
const ZOOMS: [f32; 7] = [0.5, 0.75, 1.0, 1.5, 2.0, 3.0, 4.0];
const ZOOM_MIN: f32 = 0.5;
const ZOOM_MAX: f32 = 4.0;
const ZOOM_STEP: f32 = 0.25;
const MAP_STEPS: [i32; 6] = [1, 2, 4, 8, 16, 32];
const MAP_ZOOM_NAMES: [&str; 6] = ["1 格/格", "2 格/格", "4 格/格", "8 格/格", "16 格/格", "32 格/格"];
const CORNER_NAMES: [&str; 4] = ["左上", "右上", "左下", "右下"];
const OUTLINE_NAMES: [&str; 4] = ["黑色", "石头", "竹子", "无"];
const WAYPOINT_COLORS: [u32; 12] = [
    0xFFFF5555, 0xFFFFD24A, 0xFFFFFF55, 0xFF7BFF7B, 0xFF55FFD2, 0xFF55C8FF, 0xFF7B8CFF, 0xFFC77DFF,
    0xFFFF7BD2, 0xFFFFFFFF, 0xFFFF9A4A, 0xFFA8E6CF,
];
const PAGE_NAMES: [&str; 4] = ["地图", "雷达", "路径点", "其他"];

const MAX_WP_ROWS: usize = 5;
const MAX_ROWS: usize = 10;
const MAX_MAP_COLS: usize = 96;
const MAX_MAP_ROWS: usize = 64;
const MAX_MAP_CELLS: usize = 6400;

// Shared menu palette (matches the dark card style of the user's Tweakeroo menu).
const C_BORDER: u32 = 0xFF_2B_3A_4E;
const C_BG: u32 = 0xF5_0F_15_1E;
const C_HEADER: u32 = 0xFF_18_24_33;
const C_DIVIDER: u32 = 0xFF_2F_42_5A;
const C_ACCENT: u32 = 0xFF_4E_A1_FF;
const C_TEXT: u32 = 0xFF_EA_F2_FF;
const C_MUTED: u32 = 0xFF_8B_9B_B0;
const C_ROW: u32 = 0xFF_18_21_2E;
const C_ROW_ON: u32 = 0xFF_15_3A_2B;
const C_ON_TXT: u32 = 0xFF_8F_F0_B0;
const C_CYCLE_TXT: u32 = 0xFF_9C_D6_FF;
const C_ROW_ACT: u32 = 0xFF_22_31_46;
const C_ACT_TXT: u32 = 0xFF_FF_D4_79;
const C_ROW_HOVER: u32 = 0x22_FF_FF_FF;
const C_TAB_SEL: u32 = 0xCC_1E_4C_7A;

const ROW_H: f32 = 16.0;
const ROW_GAP: f32 = 2.0;
const PANEL_PAD: f32 = 6.0;
const PANEL_HEAD: f32 = 23.0;
const TAB_H: f32 = 15.0;
const HEAD_BTN_W: f32 = 42.0;
const HEAD_BTN_H: f32 = 15.0;
const PANEL_MIN_W: f32 = 214.0;

#[derive(Clone)]
struct Waypoint {
    name: String,
    x: f64,
    y: f64,
    z: f64,
    color: usize,
    dim: String,
    visible: bool,
    death: bool,
}

struct MapCache {
    key: (i32, i32, i32, String, usize, usize),
    cols: usize,
    rows: usize,
    step: i32,
    cell: f32,
    pixels: Vec<u32>,
    heights: Vec<Option<i32>>,
    valid: bool,
    refreshed_ms: u64,
}

impl MapCache {
    fn new() -> Self {
        Self {
            key: (0, 0, 0, String::new(), 0, 0),
            cols: 0,
            rows: 0,
            step: 0,
            cell: 2.0,
            pixels: Vec::new(),
            heights: Vec::new(),
            valid: false,
            refreshed_ms: 0,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    None,
    ToggleEnabled,
    CycleCorner,
    CycleSize,
    ToggleRound,
    CycleZoom,
    ToggleRotate,
    ToggleCoords,
    ToggleBiome,
    CycleOutline,
    ToggleRadar,
    ToggleRadarPlayers,
    ToggleRadarHostile,
    ToggleRadarNeutral,
    ToggleRadarPassive,
    ToggleRadarItems,
    ToggleRadarOther,
    ToggleWaypoints,
    ToggleWpLabels,
    ToggleWpDistance,
    ToggleDeathWp,
    AddWpHere,
    OpenWpList,
    ClearWps,
    OpenMap,
    ToggleGrid,
    ResetDefaults,
    Page(usize),
    MapCenter,
    MapZoomIn,
    MapZoomOut,
    MapAddWp,
    MapOpenWpList,
}

struct Ui {
    loaded: bool,
    // --- minimap settings ---
    enabled: bool,
    corner: usize,
    size_idx: usize,
    round: bool,
    zoom: f32,
    hidden: bool,
    rotate: bool,
    coords: bool,
    biome: bool,
    outline: usize,
    // --- entity radar ---
    radar: bool,
    radar_players: bool,
    radar_hostile: bool,
    radar_neutral: bool,
    radar_passive: bool,
    radar_items: bool,
    radar_other: bool,
    // --- waypoints ---
    show_wps: bool,
    wp_labels: bool,
    wp_distance: bool,
    death_wps: bool,
    chunk_grid: bool,
    wps: Vec<Waypoint>,
    wp_page: usize,
    // --- settings menu ---
    menu: bool,
    menu_page: usize,
    menu_vis: f32,
    page_anim: f32,
    last_ms: u64,
    panel: [f32; 4],
    close_rect: [f32; 4],
    tabs: [[f32; 4]; 4],
    rows: [[f32; 4]; MAX_ROWS],
    actions: Vec<Action>,
    row_count: usize,
    // --- waypoint list menu ---
    wp_menu: bool,
    wp_vis: f32,
    wp_panel: [f32; 4],
    wp_close: [f32; 4],
    wp_rows: [[f32; 4]; MAX_WP_ROWS],
    wp_color: [[f32; 4]; MAX_WP_ROWS],
    wp_vis_btn: [[f32; 4]; MAX_WP_ROWS],
    wp_name_btn: [[f32; 4]; MAX_WP_ROWS],
    wp_tp_btn: [[f32; 4]; MAX_WP_ROWS],
    wp_del: [[f32; 4]; MAX_WP_ROWS],
    wp_add_btn: [f32; 4],
    wp_prev: [f32; 4],
    wp_next: [f32; 4],
    wp_row_count: usize,
    // --- full-screen map ---
    map_open: bool,
    map_vis: f32,
    map_cx: f64,
    map_cz: f64,
    map_zoom: usize,
    map_panel: [f32; 4],
    map_rect: [f32; 4],
    map_close: [f32; 4],
    map_center_btn: [f32; 4],
    map_zoom_out: [f32; 4],
    map_zoom_in: [f32; 4],
    map_add_btn: [f32; 4],
    map_wp_btn: [f32; 4],
    map_cols: usize,
    map_rows: usize,
    map_cell: f32,
    map_drag: bool,
    map_drag_moved: bool,
    map_drag_start: [f32; 2],
    map_drag_cx: f64,
    map_drag_cz: f64,
    map: MapCache,
    // --- HUD hit rects / cached live data ---
    hud_map_rect: [f32; 4],
    hud_zoom_in: [f32; 4],
    hud_zoom_out: [f32; 4],
    pending_add: Option<([f64; 3], String)>,
    touch_id: Option<u64>,
    touch_start: [f32; 2],
    touch_moved: bool,
    entities: Vec<NearbyEntity>,
    biome_id: Option<String>,
    dim: String,
    tick: u32,
    last_pos: [f64; 3],
    was_alive: bool,
    death_guard: bool,
    toast: String,
    toast_until: u64,
    drawn_ms: u64,
    hud_size: [f32; 2],
}

impl Ui {
    fn new() -> Self {
        Self {
            loaded: false,
            enabled: true,
            corner: 1, // top-right, the vanilla/native minimap default
            size_idx: 1,
            round: false,
            zoom: 1.0,
            hidden: false,
            rotate: false,
            coords: false,
            biome: false,
            outline: 0,
            radar: true,
            radar_players: true,
            radar_hostile: true,
            radar_neutral: true,
            radar_passive: true,
            radar_items: true,
            radar_other: true,
            show_wps: true,
            wp_labels: true,
            wp_distance: true,
            death_wps: true,
            chunk_grid: false,
            wps: Vec::new(),
            wp_page: 0,
            menu: false,
            menu_page: 0,
            menu_vis: 0.0,
            page_anim: 1.0,
            last_ms: 0,
            panel: [0.0; 4],
            close_rect: [0.0; 4],
            tabs: [[0.0; 4]; 4],
            rows: [[0.0; 4]; MAX_ROWS],
            actions: Vec::new(),
            row_count: 0,
            wp_menu: false,
            wp_vis: 0.0,
            wp_panel: [0.0; 4],
            wp_close: [0.0; 4],
            wp_rows: [[0.0; 4]; MAX_WP_ROWS],
            wp_color: [[0.0; 4]; MAX_WP_ROWS],
            wp_vis_btn: [[0.0; 4]; MAX_WP_ROWS],
            wp_name_btn: [[0.0; 4]; MAX_WP_ROWS],
            wp_tp_btn: [[0.0; 4]; MAX_WP_ROWS],
            wp_del: [[0.0; 4]; MAX_WP_ROWS],
            wp_add_btn: [0.0; 4],
            wp_prev: [0.0; 4],
            wp_next: [0.0; 4],
            wp_row_count: 0,
            map_open: false,
            map_vis: 0.0,
            map_cx: 0.0,
            map_cz: 0.0,
            map_zoom: 1,
            map_panel: [0.0; 4],
            map_rect: [0.0; 4],
            map_close: [0.0; 4],
            map_center_btn: [0.0; 4],
            map_zoom_out: [0.0; 4],
            map_zoom_in: [0.0; 4],
            map_add_btn: [0.0; 4],
            map_wp_btn: [0.0; 4],
            map_cols: 0,
            map_rows: 0,
            map_cell: 2.0,
            map_drag: false,
            map_drag_moved: false,
            map_drag_start: [0.0; 2],
            map_drag_cx: 0.0,
            map_drag_cz: 0.0,
            map: MapCache::new(),
            hud_map_rect: [0.0; 4],
            hud_zoom_in: [0.0; 4],
            hud_zoom_out: [0.0; 4],
            pending_add: None,
            touch_id: None,
            touch_start: [0.0; 2],
            touch_moved: false,
            entities: Vec::new(),
            biome_id: None,
            dim: String::new(),
            tick: 0,
            last_pos: [0.0; 3],
            was_alive: false,
            death_guard: false,
            toast: String::new(),
            toast_until: 0,
            drawn_ms: 0,
            hud_size: [0.0; 2],
        }
    }

    fn reset_settings(&mut self) {
        let wps = std::mem::take(&mut self.wps);
        let dim = std::mem::take(&mut self.dim);
        let loaded = self.loaded;
        *self = Self::new();
        self.wps = wps;
        self.dim = dim;
        self.loaded = loaded;
    }

    fn current_corner(&self) -> Corner {
        Corner::ALL[self.corner.min(3)]
    }

    fn current_size(&self) -> f32 {
        SIZES[self.size_idx.min(SIZES.len() - 1)]
    }

    fn current_zoom(&self) -> f32 {
        self.zoom.clamp(ZOOM_MIN, ZOOM_MAX)
    }
}

static UI: Mutex<Option<Ui>> = Mutex::new(None);
static HUD_SIZE: Mutex<[f32; 2]> = Mutex::new([0.0, 0.0]);
static SCREEN_SEEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn with_ui<R>(f: impl FnOnce(&mut Ui) -> R) -> R {
    let mut slot = lock(&UI);
    let ui = slot.get_or_insert_with(Ui::new);
    f(ui)
}

fn screen_up(host: &dyn ClientHost) -> bool {
    host.millis()
        .saturating_sub(SCREEN_SEEN.load(std::sync::atomic::Ordering::Relaxed))
        < 250
}

fn hit(rect: [f32; 4], point: [f32; 2], pad: f32) -> bool {
    rect[2] > 0.0
        && rect[3] > 0.0
        && point[0] >= rect[0] - pad
        && point[0] <= rect[0] + rect[2] + pad
        && point[1] >= rect[1] - pad
        && point[1] <= rect[1] + rect[3] + pad
}

fn fade(color: u32, alpha: f32) -> u32 {
    let a = alpha.clamp(0.0, 1.0);
    let base = (color >> 24) & 0xFF;
    let na = ((base as f32) * a).round() as u32;
    (color & 0x00FF_FFFF) | (na.min(0xFF) << 24)
}

fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t) * (1.0 - t) * (1.0 - t)
}

fn tri_quad(
    out: &mut Vec<[GuiVertex; 3]>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    argb: u32,
) {
    let v = |px: f32, py: f32| GuiVertex {
        pos: [px, py],
        argb,
    };
    out.push([v(x, y), v(x + w, y), v(x + w, y + h)]);
    out.push([v(x, y), v(x + w, y + h), v(x, y + h)]);
}

fn tri_diamond(out: &mut Vec<[GuiVertex; 3]>, cx: f32, cy: f32, r: f32, argb: u32) {
    let top = GuiVertex { pos: [cx, cy - r], argb };
    let right = GuiVertex { pos: [cx + r, cy], argb };
    let bottom = GuiVertex { pos: [cx, cy + r], argb };
    let left = GuiVertex { pos: [cx - r, cy], argb };
    out.push([top, right, bottom]);
    out.push([top, bottom, left]);
}

fn tri_triangle(out: &mut Vec<[GuiVertex; 3]>, pts: [[f32; 2]; 3], argb: u32) {
    out.push([
        GuiVertex { pos: pts[0], argb },
        GuiVertex { pos: pts[1], argb },
        GuiVertex { pos: pts[2], argb },
    ]);
}

// ---------------------------------------------------------------------------
// Persistence
// ---------------------------------------------------------------------------

fn save_state(host: &dyn ClientHost, ui: &Ui) {
    let mut s = String::new();
    s.push_str("v=1\n");
    s.push_str(&format!("enabled={}\n", u8::from(ui.enabled)));
    s.push_str(&format!("hidden={}\n", u8::from(ui.hidden)));
    s.push_str(&format!("corner={}\n", ui.corner));
    s.push_str(&format!("size={}\n", ui.size_idx));
    s.push_str(&format!("round={}\n", u8::from(ui.round)));
    s.push_str(&format!("zoomv={:.3}\n", ui.current_zoom()));
    s.push_str(&format!("rotate={}\n", u8::from(ui.rotate)));
    s.push_str(&format!("coords={}\n", u8::from(ui.coords)));
    s.push_str(&format!("biome={}\n", u8::from(ui.biome)));
    s.push_str(&format!("outline={}\n", ui.outline));
    s.push_str(&format!("radar={}\n", u8::from(ui.radar)));
    s.push_str(&format!("rp={}\n", u8::from(ui.radar_players)));
    s.push_str(&format!("rh={}\n", u8::from(ui.radar_hostile)));
    s.push_str(&format!("rn={}\n", u8::from(ui.radar_neutral)));
    s.push_str(&format!("ra={}\n", u8::from(ui.radar_passive)));
    s.push_str(&format!("ri={}\n", u8::from(ui.radar_items)));
    s.push_str(&format!("ro={}\n", u8::from(ui.radar_other)));
    s.push_str(&format!("wpshow={}\n", u8::from(ui.show_wps)));
    s.push_str(&format!("wplabels={}\n", u8::from(ui.wp_labels)));
    s.push_str(&format!("wpdistance={}\n", u8::from(ui.wp_distance)));
    s.push_str(&format!("death={}\n", u8::from(ui.death_wps)));
    s.push_str(&format!("grid={}\n", u8::from(ui.chunk_grid)));
    for w in &ui.wps {
        s.push_str(&format!(
            "wp={}|{}|{}|{}|{}|{}|{}|{}\n",
            w.name,
            w.x,
            w.y,
            w.z,
            w.color,
            u8::from(w.visible),
            u8::from(w.death),
            w.dim
        ));
    }
    host.set_setting(MOD_ID, SETTINGS_KEY, &s);
    if let Ok(path) = ConfigPath::new(SETTINGS_FILE) {
        let _ = host.config_files().write(&path, s.as_bytes());
    }
}

fn apply_state_text(text: &str, ui: &mut Ui) {
    ui.reset_settings();
    let mut wps = Vec::new();
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let v = value.trim();
        let b = v == "1" || v.eq_ignore_ascii_case("true");
        match key {
            "enabled" => ui.enabled = b,
            "hidden" => ui.hidden = b,
            "corner" => ui.corner = v.parse().unwrap_or(1).min(3),
            "size" => ui.size_idx = v.parse().unwrap_or(1).min(SIZES.len() - 1),
            "round" => ui.round = b,
            "zoomv" => ui.zoom = v.parse::<f32>().unwrap_or(1.0).clamp(ZOOM_MIN, ZOOM_MAX),
            "zoom" => {
                let idx = v.parse().unwrap_or(2).min(ZOOMS.len() - 1);
                ui.zoom = ZOOMS[idx];
            }
            "rotate" => ui.rotate = b,
            "coords" => ui.coords = b,
            "biome" => ui.biome = b,
            "outline" => ui.outline = v.parse().unwrap_or(0).min(OUTLINE_NAMES.len() - 1),
            "radar" => ui.radar = b,
            "rp" => ui.radar_players = b,
            "rh" => ui.radar_hostile = b,
            "rn" => ui.radar_neutral = b,
            "ra" => ui.radar_passive = b,
            "ri" => ui.radar_items = b,
            "ro" => ui.radar_other = b,
            "wpshow" => ui.show_wps = b,
            "wplabels" => ui.wp_labels = b,
            "wpdistance" => ui.wp_distance = b,
            "death" => ui.death_wps = b,
            "grid" => ui.chunk_grid = b,
            "wp" => {
                let parts: Vec<&str> = value.split('|').collect();
                if parts.len() >= 8 {
                    let name = parts[0].trim();
                    let (Ok(x), Ok(y), Ok(z)) = (
                        parts[1].trim().parse::<f64>(),
                        parts[2].trim().parse::<f64>(),
                        parts[3].trim().parse::<f64>(),
                    ) else {
                        continue;
                    };
                    if !x.is_finite() || !y.is_finite() || !z.is_finite() || name.is_empty() {
                        continue;
                    }
                    wps.push(Waypoint {
                        name: name.to_owned(),
                        x,
                        y,
                        z,
                        color: parts[4].trim().parse::<usize>().unwrap_or(0) % WAYPOINT_COLORS.len(),
                        dim: parts[7].trim().to_owned(),
                        visible: parts[5].trim() == "1",
                        death: parts[6].trim() == "1",
                    });
                }
            }
            _ => {}
        }
    }
    ui.wps = wps;
    ui.wp_page = 0;
    ui.wp_menu = false;
    ui.menu = false;
    ui.map_open = false;
}

fn load_state(host: &dyn ClientHost, ui: &mut Ui) {
    // 1) Registered setting: survives a launcher restart.
    if let Some(text) = host.setting(MOD_ID, SETTINGS_KEY) {
        if text.contains("v=1") {
            apply_state_text(&text, ui);
            return;
        }
    }
    // 2) Config file fallback.
    if let Ok(path) = ConfigPath::new(SETTINGS_FILE) {
        if let Ok(bytes) = host.config_files().read(&path) {
            if let Ok(text) = String::from_utf8(bytes) {
                apply_state_text(&text, ui);
            }
        }
    }
}

fn next_name(wps: &[Waypoint], base: &str) -> String {
    for n in 1..=9999 {
        let candidate = format!("{base} {n}");
        if !wps.iter().any(|w| w.name == candidate) {
            return candidate;
        }
    }
    base.to_owned()
}

fn add_waypoint_at(
    ui: &mut Ui,
    name: String,
    x: f64,
    y: f64,
    z: f64,
    dim: String,
    death: bool,
) {
    let color = if death {
        0 // red
    } else {
        ui.wps.len() % WAYPOINT_COLORS.len()
    };
    ui.wps.push(Waypoint {
        name,
        x,
        y,
        z,
        color,
        dim,
        visible: true,
        death,
    });
}

fn sanitize_name(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.trim().chars() {
        if out.chars().count() >= 24 {
            break;
        }
        let c = if ch == '|' {
            '｜'
        } else if ch.is_control() {
            ' '
        } else {
            ch
        };
        out.push(c);
    }
    out.trim().to_owned()
}

fn clamp_zoom(z: f32) -> f32 {
    (z.clamp(ZOOM_MIN, ZOOM_MAX) * 100.0).round() / 100.0
}

fn adjust_zoom(ui: &mut Ui, dir: f32) {
    ui.zoom = clamp_zoom(ui.current_zoom() + dir * ZOOM_STEP);
}

fn next_preset_zoom(z: f32) -> f32 {
    for p in ZOOMS {
        if p > z + 0.001 {
            return p;
        }
    }
    ZOOMS[0]
}

fn begin_add_prompt(
    host: &mut dyn ClientHost,
    ui: &mut Ui,
    x: f64,
    y: f64,
    z: f64,
    dim: String,
    now: u64,
) {
    ui.pending_add = Some(([x, y, z], dim));
    match host.open_chat("xminimap_add ") {
        Ok(()) => {
            ui.menu = false;
            ui.wp_menu = false;
            ui.map_open = false;
            ui.map_drag = false;
        }
        Err(_) => {
            ui.pending_add = None;
            set_toast(ui, now, "无法打开名称输入框");
        }
    }
}

fn begin_rename_prompt(host: &mut dyn ClientHost, ui: &mut Ui, idx: usize, now: u64) {
    let Some(w) = ui.wps.get(idx).cloned() else {
        return;
    };
    ui.pending_add = None;
    let prompt = format!("xminimap_rename {} {}", idx, w.name);
    match host.open_chat(&prompt) {
        Ok(()) => {
            ui.menu = false;
            ui.wp_menu = false;
            ui.map_open = false;
            ui.map_drag = false;
        }
        Err(_) => set_toast(ui, now, "无法打开名称输入框"),
    }
}

fn teleport_to_waypoint(host: &mut dyn ClientHost, ui: &mut Ui, idx: usize, now: u64) {
    let Some(w) = ui.wps.get(idx).cloned() else {
        return;
    };
    let dim = w.dim.trim();
    let cmd = if dim.is_empty() || dim == ui.dim {
        format!("/tp @s {:.2} {:.2} {:.2}", w.x, w.y, w.z)
    } else {
        format!(
            "/execute in {} run tp @s {:.2} {:.2} {:.2}",
            dim, w.x, w.y, w.z
        )
    };
    match host.send_chat(&cmd) {
        Ok(()) => {
            ui.menu = false;
            ui.wp_menu = false;
            ui.map_open = false;
            ui.map_drag = false;
            set_toast(ui, now, "已发送传送指令（需作弊或 OP 权限）");
        }
        Err(_) => set_toast(ui, now, "传送指令发送失败"),
    }
}

fn head_item_for_kind(kind: &str) -> Option<&'static str> {
    let p = kind.rsplit(':').next().unwrap_or(kind);
    Some(match p {
        "player" => "minecraft:player_head",
        "zombie" | "husk" | "drowned" | "zombie_villager" => "minecraft:zombie_head",
        "skeleton" | "stray" | "bogged" => "minecraft:skeleton_skull",
        "wither_skeleton" => "minecraft:wither_skeleton_skull",
        "creeper" => "minecraft:creeper_head",
        "piglin" | "piglin_brute" | "zombified_piglin" => "minecraft:piglin_head",
        "ender_dragon" => "minecraft:dragon_head",
        _ => return None,
    })
}

// ItemKey is stable for the lifetime of the game process, so resolve each kind once
// instead of parsing the identifier and crossing the host boundary every frame.
static HEAD_KEYS: Mutex<Vec<(&'static str, Option<ItemKey>)>> = Mutex::new(Vec::new());

fn head_key_for_kind(host: &dyn ClientHost, kind: &str) -> Option<ItemKey> {
    let item_id = head_item_for_kind(kind)?;
    {
        let cache = lock(&HEAD_KEYS);
        if let Some((_, key)) = cache.iter().find(|(id, _)| *id == item_id) {
            return *key;
        }
    }
    let key = Identifier::parse(item_id)
        .ok()
        .and_then(|id| host.item_key(&id));
    let mut cache = lock(&HEAD_KEYS);
    if !cache.iter().any(|(id, _)| *id == item_id) {
        cache.push((item_id, key));
    }
    key
}

// ---------------------------------------------------------------------------
// Live data helpers
// ---------------------------------------------------------------------------

fn player_view(host: &dyn ClientHost) -> Option<([f64; 3], f32, bool)> {
    if let Some(p) = host.local_player() {
        let e = p.entity();
        if let Some(pos) = e.position(host) {
            let yaw = e
                .rotation(host)
                .map(|r| r[0])
                .or_else(|| host.camera().map(|c| c.yaw))
                .unwrap_or(0.0);
            let alive = host
                .living(e)
                .and_then(|l| l.alive(host))
                .unwrap_or(true);
            return Some((pos, yaw, alive));
        }
    }
    host.camera().map(|c| (c.position, c.yaw, true))
}

fn effect_rows_height(host: &dyn ClientHost, player: Option<mod_api::PlayerRef>) -> f32 {
    let Some(p) = player else {
        return 0.0;
    };
    let Some(living) = host.living(p.entity()) else {
        return 0.0;
    };
    let Some(effects) = living.effects(host) else {
        return 0.0;
    };
    if effects.is_empty() {
        return 0.0;
    }
    const HARMFUL: [&str; 16] = [
        "poison",
        "wither",
        "hunger",
        "slowness",
        "mining_fatigue",
        "weakness",
        "levitation",
        "bad_omen",
        "darkness",
        "instant_damage",
        "nausea",
        "blindness",
        "unluck",
        "infected",
        "weaving",
        "oozing",
    ];
    let harmful = effects.iter().any(|e| {
        let name = e.id.id(host);
        let path = name.rsplit(':').next().unwrap_or(&name);
        HARMFUL.contains(&path)
    });
    if harmful { 50.0 } else { 25.0 }
}

fn minimap_rect(host: &dyn ClientHost, ui: &Ui, screen: [f32; 2]) -> [f32; 4] {
    let sz = ui.current_size();
    let corner = ui.current_corner();
    let x = if matches!(corner, Corner::TopLeft | Corner::BottomLeft) {
        2.0
    } else {
        (screen[0] - 2.0 - sz).max(2.0)
    };
    let y = match corner {
        Corner::TopLeft => 2.0,
        Corner::TopRight => effect_rows_height(host, host.local_player()) + 2.0,
        Corner::BottomLeft | Corner::BottomRight => (screen[1] - 2.0 - sz).max(2.0),
    };
    [x, y, sz, sz]
}

fn project_to_map(
    dx: f64,
    dz: f64,
    yaw: f32,
    rotate: bool,
    bpp: f32,
    half: f32,
) -> [f32; 2] {
    let bpp = f64::from(bpp);
    let (u, v) = if !rotate {
        (dx / bpp, dz / bpp)
    } else {
        let (s, c) = f64::from(yaw).to_radians().sin_cos();
        ((-dx * c - dz * s) / bpp, (dx * s - dz * c) / bpp)
    };
    [half + u as f32, half + v as f32]
}

fn in_round(u: f32, v: f32, half: f32, round: bool) -> bool {
    if round {
        let r = (half - 1.5).max(1.0);
        u * u + v * v <= r * r
    } else {
        u >= 1.0 && v >= 1.0 && u <= half * 2.0 - 1.0 && v <= half * 2.0 - 1.0
    }
}

fn biome_cn(id: &str) -> String {
    let path = id.rsplit(':').next().unwrap_or(id);
    let cn = match path {
        "plains" => "平原",
        "sunflower_plains" => "向日葵平原",
        "forest" => "森林",
        "flower_forest" => "繁花森林",
        "birch_forest" => "桦木森林",
        "old_growth_birch_forest" => "原始桦木森林",
        "dark_forest" => "黑森林",
        "taiga" => "针叶林",
        "old_growth_pine_taiga" => "原始松木针叶林",
        "old_growth_spruce_taiga" => "原始云杉针叶林",
        "snowy_taiga" => "积雪针叶林",
        "desert" => "沙漠",
        "badlands" => "恶地",
        "eroded_badlands" => "风蚀恶地",
        "wooded_badlands" => "疏林恶地",
        "savanna" => "热带草原",
        "savanna_plateau" => "热带高原",
        "windswept_savanna" => "风袭热带草原",
        "jungle" => "丛林",
        "sparse_jungle" => "稀疏丛林",
        "bamboo_jungle" => "竹林",
        "swamp" => "沼泽",
        "mangrove_swamp" => "红树林沼泽",
        "river" => "河流",
        "frozen_river" => "冻河",
        "ocean" => "海洋",
        "warm_ocean" => "暖水海洋",
        "lukewarm_ocean" => "温水海洋",
        "deep_ocean" => "深海",
        "deep_lukewarm_ocean" => "温水深海",
        "cold_ocean" => "冷水海洋",
        "deep_cold_ocean" => "冷水深海",
        "frozen_ocean" => "冻洋",
        "deep_frozen_ocean" => "封冻深海",
        "beach" => "沙滩",
        "snowy_beach" => "雪滩",
        "stony_shore" => "石岸",
        "mountains" | "windswept_hills" => "山地",
        "meadow" => "草甸",
        "cherry_grove" => "樱花树林",
        "grove" => "雪林",
        "snowy_slopes" => "积雪山坡",
        "frozen_peaks" => "冰封山峰",
        "jagged_peaks" => "尖峭山峰",
        "stony_peaks" => "裸岩山峰",
        "snowy_plains" => "雪原",
        "ice_spikes" => "冰刺之地",
        "mushroom_fields" => "蘑菇岛",
        "dripstone_caves" => "溶洞",
        "lush_caves" => "繁茂洞穴",
        "nether_wastes" => "下界荒地",
        "crimson_forest" => "绯红森林",
        "warped_forest" => "诡异森林",
        "soul_sand_valley" => "灵魂沙峡谷",
        "basalt_deltas" => "玄武岩三角洲",
        "the_end" => "末地",
        "end_highlands" => "末地高地",
        "end_midlands" => "末地内陆",
        "end_barrens" => "末地荒地",
        "small_end_islands" => "末地小岛",
        "the_void" => "虚空",
        _ => return format!("未知群系 ({path})"),
    };
    cn.to_owned()
}

fn is_other_entity(kind: &str) -> bool {
    let p = kind.rsplit(':').next().unwrap_or(kind);
    if p == "item" || p == "player" {
        return false;
    }
    matches!(
        p,
        "experience_orb"
            | "arrow"
            | "spectral_arrow"
            | "tipped_arrow"
            | "armor_stand"
            | "painting"
            | "item_frame"
            | "glow_item_frame"
            | "falling_block"
            | "lightning_bolt"
            | "area_effect_cloud"
            | "end_crystal"
            | "fireball"
            | "small_fireball"
            | "dragon_fireball"
            | "wither_skull"
            | "trident"
            | "snowball"
            | "egg"
            | "ender_pearl"
            | "eye_of_ender"
            | "potion"
            | "experience_bottle"
            | "firework_rocket"
            | "fishing_bobber"
            | "llama_spit"
            | "shulker_bullet"
            | "marker"
            | "interaction"
            | "display"
            | "block_display"
            | "item_display"
            | "text_display"
    ) || p.ends_with("_boat")
        || p.ends_with("_raft")
        || p.contains("minecart")
}

fn is_neutral(kind: &str) -> bool {
    let p = kind.rsplit(':').next().unwrap_or(kind);
    matches!(
        p,
        "enderman"
            | "wolf"
            | "bee"
            | "piglin"
            | "zombified_piglin"
            | "iron_golem"
            | "panda"
            | "polar_bear"
            | "llama"
            | "trader_llama"
            | "goat"
            | "dolphin"
    )
}

fn is_hostile(kind: &str) -> bool {
    let p = kind.rsplit(':').next().unwrap_or(kind);
    if is_neutral(kind) {
        return false;
    }
    matches!(
        p,
        "zombie"
            | "husk"
            | "drowned"
            | "zombie_villager"
            | "skeleton"
            | "stray"
            | "wither_skeleton"
            | "creeper"
            | "spider"
            | "cave_spider"
            | "witch"
            | "blaze"
            | "ghast"
            | "slime"
            | "magma_cube"
            | "phantom"
            | "pillager"
            | "vindicator"
            | "evoker"
            | "ravager"
            | "vex"
            | "wither"
            | "ender_dragon"
            | "guardian"
            | "elder_guardian"
            | "silverfish"
            | "endermite"
            | "shulker"
            | "hoglin"
            | "zoglin"
            | "piglin_brute"
            | "breeze"
            | "bogged"
    ) || p.contains("zombie")
        || p.ends_with("_skeleton")
}

fn entity_dot_color(ui: &Ui, kind: &str) -> Option<u32> {
    if !ui.radar {
        return None;
    }
    if kind == "minecraft:player" {
        return ui.radar_players.then_some(0xFFFF_FFFF);
    }
    if kind == "minecraft:item" || kind.ends_with(":item") {
        return ui.radar_items.then_some(0xFF3F_D8FF);
    }
    if is_other_entity(kind) {
        return ui.radar_other.then_some(0xFFC7_7DFF);
    }
    if is_hostile(kind) {
        return ui.radar_hostile.then_some(0xFFFF_5555);
    }
    if is_neutral(kind) {
        return ui.radar_neutral.then_some(0xFFFF_D24A);
    }
    ui.radar_passive.then_some(0xFF7B_E87B)
}

fn format_dist(dx: f64, dy: f64, dz: f64) -> String {
    let d = (dx * dx + dy * dy + dz * dz).sqrt();
    if d >= 1000.0 {
        format!("{:.1}km", d / 1000.0)
    } else {
        format!("{}m", d.round() as i64)
    }
}

// ---------------------------------------------------------------------------
// Drawing: minimap HUD overlay
// ---------------------------------------------------------------------------

fn draw_minimap_frame(
    batch: &mut dyn mod_api::DrawContext,
    rect: [f32; 4],
    outline: usize,
    round: bool,
) {
    let [x, y, w, h] = rect;
    let colors: (u32, u32, u32) = match outline {
        0 => (0xFF050505, 0xFF181818, 0x66FFFFFF),
        1 => (0xFF_3A3A_3A, 0xFF_6B6B6B, 0xFF_9E9E9E),
        2 => (0xFF_3D5A24, 0xFF_86A858, 0xCC_C6D88A),
        _ => return,
    };
    if !round {
        let t = 2.0;
        batch.fill([x - t, y - t, w + t * 2.0, t], colors.0);
        batch.fill([x - t, y + h, w + t * 2.0, t], colors.0);
        batch.fill([x - t, y, t, h], colors.0);
        batch.fill([x + w, y, t, h], colors.0);
        batch.fill([x - t, y - t, w + t * 2.0, 1.0], colors.1);
        batch.fill([x - t, y + h + t - 1.0, w + t * 2.0, 1.0], colors.1);
        batch.fill([x - t, y - t, 1.0, h + t * 2.0], colors.1);
        batch.fill([x + w + t - 1.0, y - t, 1.0, h + t * 2.0], colors.1);
        // corner studs for the bamboo look
        if outline == 2 {
            for [cx, cy] in [[x - t, y - t], [x + w, y - t], [x - t, y + h], [x + w, y + h]] {
                batch.fill([cx - 1.0, cy - 1.0, 4.0, 4.0], 0xFF_6B4A2A);
            }
        }
        batch.fill([x + 1.0, y + 1.0, w - 2.0, 1.0], fade(colors.2, 0.35));
    } else {
        let cx = x + w * 0.5;
        let cy = y + h * 0.5;
        let r1 = w * 0.5 + 1.0;
        let r0 = w * 0.5 - 2.0;
        let seg = 32usize;
        for i in 0..seg {
            let a0 = std::f32::consts::TAU * i as f32 / seg as f32;
            let a1 = std::f32::consts::TAU * (i + 1) as f32 / seg as f32;
            let p = |r: f32, a: f32| [cx + r * a.cos(), cy + r * a.sin()];
            let outer = [p(r1, a0), p(r1, a1), p(r0, a1), p(r0, a0)];
            batch.quad(outer, colors.0);
            if i % 2 == 0 {
                let q0 = [p(r0 + 0.8, a0), p(r0 + 0.8, a1), p(r0, a1), p(r0, a0)];
                batch.quad(q0, colors.1);
            }
        }
    }
}

fn draw_minimap_overlay(
    host: &dyn ClientHost,
    batch: &mut dyn mod_api::DrawContext,
    ui: &mut Ui,
    pos: [f64; 3],
    yaw: f32,
    now: u64,
) {
    if !ui.enabled || ui.hidden {
        ui.hud_map_rect = [0.0; 4];
        ui.hud_zoom_in = [0.0; 4];
        ui.hud_zoom_out = [0.0; 4];
        return;
    }
    let size = batch.size();
    let rect = minimap_rect(host, ui, size);
    ui.hud_map_rect = rect;
    ui.hud_zoom_in = [0.0; 4];
    ui.hud_zoom_out = [0.0; 4];
    let corner = ui.current_corner();
    if (corner == Corner::TopLeft || corner == Corner::TopRight) && !host.native_corner_shown(corner) {
        ui.hud_map_rect = [0.0; 4];
        return;
    }
    let [mx, my, ms, _] = rect;
    let half = ms * 0.5;
    let cx = mx + half;
    let cy = my + half;
    // The native minimap texture is 128x128 and is scaled to `ms` GUI pixels.
    let screen_bpp = ui.current_zoom() * 128.0 / ms.max(1.0);
    let shape_round = ui.round;
    let dim = ui.dim.as_str();

    // Frame around the native map image.
    draw_minimap_frame(batch, rect, ui.outline, shape_round);

    let mut tris: Vec<[GuiVertex; 3]> = Vec::new();
    let mut labels: Vec<(String, f32, f32, u32)> = Vec::new();
    enum RadarIcon {
        Head(ItemKey, f32),
        Model(String, f32),
    }
    let mut icons: Vec<(f32, f32, RadarIcon)> = Vec::new();
    let mut radar_tris: Vec<[GuiVertex; 3]> = Vec::new();
    let icon_sz = (ms * 0.105).clamp(8.0, 14.0);
    let mut icon_count = 0usize;

    // --- Entity radar: vanilla head / entity portraits ---
    if ui.radar {
        // `ui.entities` is nearest-first. Keep the nearest 16 portraits, then emit
        // both dots and portraits in reverse so close entities draw on top.
        for e in &ui.entities {
            if e.kind == "minecraft:player" && e.distance < 0.8 {
                continue; // the native map already draws the local player arrow
            }
            let Some(color) = entity_dot_color(ui, &e.kind) else {
                continue;
            };
            let dx = e.position[0] - pos[0];
            let dz = e.position[2] - pos[2];
            let [u, v] = project_to_map(dx, dz, yaw, ui.rotate, screen_bpp, half);
            if !in_round(u, v, half, shape_round) {
                continue;
            }
            let px = cx + u;
            let py = cy + v;
            let is_player = e.kind == "minecraft:player";
            let is_item = e.kind == "minecraft:item" || e.kind.ends_with(":item");
            let is_non_living = is_item || is_other_entity(&e.kind);
            if !is_non_living && icon_count < 16 {
                if let Some(key) = head_key_for_kind(host, &e.kind) {
                    icons.push((px, py, RadarIcon::Head(key, icon_sz)));
                    icon_count += 1;
                    continue;
                }
                icons.push((px, py, RadarIcon::Model(e.kind.clone(), icon_sz)));
                icon_count += 1;
                continue;
            }
            if is_player {
                tri_quad(&mut radar_tris, px - 2.8, py - 2.8, 5.6, 5.6, 0xE0_101820);
                tri_quad(&mut radar_tris, px - 2.0, py - 2.0, 4.0, 4.0, 0xFF_5AB4FF);
                tri_quad(&mut radar_tris, px - 1.2, py - 1.2, 2.4, 2.4, 0xFF_FFFFFF);
            } else {
                tri_quad(&mut radar_tris, px - 1.9, py - 1.9, 3.8, 3.8, 0xD0_000000);
                tri_quad(&mut radar_tris, px - 1.2, py - 1.2, 2.4, 2.4, color);
            }
        }
    }
    tris.extend(radar_tris.into_iter().rev());

    // --- Waypoints ---
    if ui.show_wps && !ui.wps.is_empty() {
        for w in &ui.wps {
            if !w.visible || w.dim != dim {
                continue;
            }
            let dx = w.x - pos[0];
            let dz = w.z - pos[2];
            let [u, v] = project_to_map(dx, dz, yaw, ui.rotate, screen_bpp, half);
            if !in_round(u, v, half, shape_round) {
                continue;
            }
            let px = cx + u;
            let py = cy + v;
            let color = WAYPOINT_COLORS[w.color % WAYPOINT_COLORS.len()];
            tri_diamond(&mut tris, px, py, 4.8, 0xF0_05070A);
            tri_diamond(&mut tris, px, py, 3.5, color);
            if ui.wp_labels {
                let dy = w.y - pos[1];
                let arrow = if dy > 4.0 {
                    " ↑"
                } else if dy < -4.0 {
                    " ↓"
                } else {
                    ""
                };
                let label = if ui.wp_distance {
                    format!(
                        "{}{} {}",
                        w.name,
                        arrow,
                        format_dist(dx, dy, dz)
                    )
                } else {
                    format!("{}{}", w.name, arrow)
                };
                labels.push((label, px + 5.5, py - 4.0, color));
            }
        }
    }

    if !tris.is_empty() {
        batch.triangles(&tris);
    }
    // Draw portraits on top of the radar dots, nearest last so nearby mobs stay readable.
    for (px, py, icon) in icons.into_iter().rev() {
        match icon {
            RadarIcon::Head(key, sz) => {
                batch.fill(
                    [px - sz * 0.5 - 1.0, py - sz * 0.5 - 1.0, sz + 2.0, sz + 2.0],
                    0x88_000000,
                );
                batch.item(key, [px - sz * 0.5, py - sz * 0.5], sz);
            }
            RadarIcon::Model(kind, sz) => {
                let r = [px - sz * 0.5, py - sz * 0.5, px + sz * 0.5, py + sz * 0.5];
                batch.fill([r[0], r[1], sz, sz], 0x66_000000);
                let view = GuiEntityView::new(
                    r,
                    sz * 0.68,
                    0.0,
                    GuiEntityLook::Turned { yaw: 0.0, pitch: 0.0 },
                );
                let _ = batch.entity(&GuiEntity::kind(kind), view);
            }
        }
    }
    for (text, x, y, color) in labels {
        let tw = batch.text_width(&text);
        let lx = x.clamp(mx + 2.0, (mx + ms - tw - 3.0).max(mx + 2.0));
        let ly = y.clamp(my + 1.0, (my + ms - 10.0).max(my + 1.0));
        batch.text(&text, [lx + 1.0, ly + 1.0], 0xD0_000000, false);
        batch.text(&text, [lx, ly], 0xFF_FFFFFF, false);
        let _ = color;
    }

    // --- Zoom buttons beside the minimap ---
    let bw = 15.0f32;
    let bh = 15.0f32;
    let gap = 2.0f32;
    let on_left = matches!(corner, Corner::TopRight | Corner::BottomRight);
    let bx = if on_left {
        (mx - bw - 3.0).max(1.0)
    } else {
        (mx + ms + 3.0).min((size[0] - bw - 1.0).max(1.0))
    };
    let plus_y = (my + ms - bh * 2.0 - gap).max(my).min((size[1] - bh * 2.0 - gap - 1.0).max(1.0));
    let plus = [bx, plus_y, bw, bh];
    let minus = [bx, plus_y + bh + gap, bw, bh];
    ui.hud_zoom_in = plus;
    ui.hud_zoom_out = minus;
    let cursor = host.cursor();
    for (r, sym, hov) in [
        (plus, "+", hit(plus, cursor, 0.0)),
        (minus, "−", hit(minus, cursor, 0.0)),
    ] {
        batch.fill(r, if hov { 0xE0_2A4466 } else { 0xD0_101922 });
        batch.fill([r[0], r[1], r[2], 1.0], 0x88_FFFFFF);
        batch.fill([r[0], r[1], 1.0, r[3]], 0x55_FFFFFF);
        let tw = batch.text_width(sym);
        batch.text(
            sym,
            [r[0] + (r[2] - tw) * 0.5, r[1] + 3.5],
            0xFF_EA_F2_FF,
            false,
        );
    }

    // --- Coordinates / biome text under (or above) the map ---
    let mut lines: Vec<String> = Vec::new();
    if ui.coords {
        lines.push(format!(
            "X {}  Y {}  Z {}",
            pos[0].floor() as i64,
            pos[1].floor() as i64,
            pos[2].floor() as i64
        ));
    }
    if ui.biome {
        let b = ui
            .biome_id
            .as_deref()
            .map(biome_cn)
            .unwrap_or_else(|| "群系未知".to_owned());
        lines.push(format!("群系: {b}"));
    }
    if !lines.is_empty() {
        let lh = 10.0;
        let mut box_w = 0.0f32;
        for l in &lines {
            box_w = box_w.max(batch.text_width(l));
        }
        box_w += 8.0;
        let box_h = lines.len() as f32 * lh + 3.0;
        let bx = (mx + (ms - box_w) * 0.5).clamp(1.0, (size[0] - box_w - 1.0).max(1.0));
        let below = cy <= size[1] * 0.5;
        let by = if below {
            my + ms + 4.0
        } else {
            (my - box_h - 4.0).max(1.0)
        };
        let by = by.min((size[1] - box_h - 1.0).max(1.0));
        batch.fill([bx, by, box_w, box_h], 0xB0_0A1018);
        for (i, l) in lines.iter().enumerate() {
            let tw = batch.text_width(l);
            batch.text(
                l,
                [bx + (box_w - tw) * 0.5, by + 2.0 + i as f32 * lh],
                0xFF_FFFFFF,
                true,
            );
        }
    }
    let _ = now;
}

// ---------------------------------------------------------------------------
// Drawing: settings menu
// ---------------------------------------------------------------------------

struct MenuItem {
    label: String,
    right: String,
    kind: RowKind,
    action: Action,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RowKind {
    On,
    Off,
    Cycle,
    Action,
    Disabled,
}

fn menu_items(ui: &Ui, page: usize) -> Vec<MenuItem> {
    let onoff = |v: bool| if v { "开 ✓" } else { "关" };
    let kind_of = |v: bool| if v { RowKind::On } else { RowKind::Off };
    let mut v = Vec::new();
    match page {
        0 => {
            v.push(MenuItem {
                label: "启用小地图".into(),
                right: onoff(ui.enabled).into(),
                kind: kind_of(ui.enabled),
                action: Action::ToggleEnabled,
            });
            v.push(MenuItem {
                label: "小地图位置".into(),
                right: format!("{} ›", CORNER_NAMES[ui.corner.min(3)]),
                kind: RowKind::Cycle,
                action: Action::CycleCorner,
            });
            v.push(MenuItem {
                label: "小地图尺寸".into(),
                right: format!("{} ›", SIZE_NAMES[ui.size_idx.min(SIZES.len() - 1)]),
                kind: RowKind::Cycle,
                action: Action::CycleSize,
            });
            v.push(MenuItem {
                label: "形状".into(),
                right: format!("{} ›", if ui.round { "圆形" } else { "方形" }),
                kind: RowKind::Cycle,
                action: Action::ToggleRound,
            });
            v.push(MenuItem {
                label: "缩放".into(),
                right: format!("{:.2} 格/像素 ›", ui.current_zoom()),
                kind: RowKind::Cycle,
                action: Action::CycleZoom,
            });
            v.push(MenuItem {
                label: "随玩家旋转".into(),
                right: onoff(ui.rotate).into(),
                kind: kind_of(ui.rotate),
                action: Action::ToggleRotate,
            });
            v.push(MenuItem {
                label: "显示坐标".into(),
                right: onoff(ui.coords).into(),
                kind: kind_of(ui.coords),
                action: Action::ToggleCoords,
            });
            v.push(MenuItem {
                label: "显示生物群系".into(),
                right: onoff(ui.biome).into(),
                kind: kind_of(ui.biome),
                action: Action::ToggleBiome,
            });
            v.push(MenuItem {
                label: "边框样式".into(),
                right: format!("{} ›", OUTLINE_NAMES[ui.outline.min(OUTLINE_NAMES.len() - 1)]),
                kind: RowKind::Cycle,
                action: Action::CycleOutline,
            });
        }
        1 => {
            v.push(MenuItem {
                label: "启用实体雷达".into(),
                right: onoff(ui.radar).into(),
                kind: kind_of(ui.radar),
                action: Action::ToggleRadar,
            });
            let mut radar_row = |label: &str, val: bool, action: Action| {
                v.push(MenuItem {
                    label: label.to_owned(),
                    right: onoff(val).into(),
                    kind: if !ui.radar {
                        RowKind::Disabled
                    } else {
                        kind_of(val)
                    },
                    action,
                });
            };
            radar_row("玩家", ui.radar_players, Action::ToggleRadarPlayers);
            radar_row("敌对生物", ui.radar_hostile, Action::ToggleRadarHostile);
            radar_row("中立生物", ui.radar_neutral, Action::ToggleRadarNeutral);
            radar_row("被动生物", ui.radar_passive, Action::ToggleRadarPassive);
            radar_row("掉落物", ui.radar_items, Action::ToggleRadarItems);
            radar_row("其他实体", ui.radar_other, Action::ToggleRadarOther);
            v.push(MenuItem {
                label: "雷达点颜色".into(),
                right: "白玩家 · 红敌 · 黄中 · 绿友".into(),
                kind: RowKind::Disabled,
                action: Action::None,
            });
        }
        2 => {
            v.push(MenuItem {
                label: "显示路径点".into(),
                right: onoff(ui.show_wps).into(),
                kind: kind_of(ui.show_wps),
                action: Action::ToggleWaypoints,
            });
            v.push(MenuItem {
                label: "显示路径点名称".into(),
                right: onoff(ui.wp_labels).into(),
                kind: kind_of(ui.wp_labels),
                action: Action::ToggleWpLabels,
            });
            v.push(MenuItem {
                label: "显示路径点距离".into(),
                right: onoff(ui.wp_distance).into(),
                kind: kind_of(ui.wp_distance),
                action: Action::ToggleWpDistance,
            });
            v.push(MenuItem {
                label: "死亡路径点".into(),
                right: onoff(ui.death_wps).into(),
                kind: kind_of(ui.death_wps),
                action: Action::ToggleDeathWp,
            });
            v.push(MenuItem {
                label: "在玩家处添加路径点".into(),
                right: "＋ 添加".into(),
                kind: RowKind::Action,
                action: Action::AddWpHere,
            });
            v.push(MenuItem {
                label: format!("路径点列表（{}）", ui.wps.len()),
                right: "打开 ›".into(),
                kind: RowKind::Action,
                action: Action::OpenWpList,
            });
            v.push(MenuItem {
                label: "清空全部路径点".into(),
                right: "清空".into(),
                kind: RowKind::Action,
                action: Action::ClearWps,
            });
        }
        _ => {
            v.push(MenuItem {
                label: "打开世界地图".into(),
                right: "打开 ›".into(),
                kind: RowKind::Action,
                action: Action::OpenMap,
            });
            v.push(MenuItem {
                label: "世界地图区块网格".into(),
                right: onoff(ui.chunk_grid).into(),
                kind: kind_of(ui.chunk_grid),
                action: Action::ToggleGrid,
            });
            v.push(MenuItem {
                label: "恢复默认设置".into(),
                right: "重置".into(),
                kind: RowKind::Action,
                action: Action::ResetDefaults,
            });
            v.push(MenuItem {
                label: "点击小地图 / Y 键打开菜单".into(),
                right: String::new(),
                kind: RowKind::Disabled,
                action: Action::None,
            });
            v.push(MenuItem {
                label: "X 世界地图 · U 路径点".into(),
                right: String::new(),
                kind: RowKind::Disabled,
                action: Action::None,
            });
            v.push(MenuItem {
                label: "= / - 或地图旁 + / − 缩放".into(),
                right: String::new(),
                kind: RowKind::Disabled,
                action: Action::None,
            });
            v.push(MenuItem {
                label: "M 键隐藏 / 显示小地图".into(),
                right: String::new(),
                kind: RowKind::Disabled,
                action: Action::None,
            });
            v.push(MenuItem {
                label: "改动会自动保存，重启后保留".into(),
                right: String::new(),
                kind: RowKind::Disabled,
                action: Action::None,
            });
        }
    }
    v
}

fn draw_settings_menu(
    host: &dyn ClientHost,
    batch: &mut dyn mod_api::DrawContext,
    ui: &mut Ui,
    dt: f32,
) -> bool {
    let size = batch.size();
    if ui.menu {
        ui.menu_vis = (ui.menu_vis + dt / 0.16).min(1.0);
    } else {
        ui.menu_vis = (ui.menu_vis - dt / 0.12).max(0.0);
    }
    if ui.menu_vis <= 0.0 && !ui.menu {
        ui.panel = [0.0; 4];
        ui.close_rect = [0.0; 4];
        ui.row_count = 0;
        ui.actions.clear();
        return false;
    }
    let anim = ease_out(ui.menu_vis);
    let a = ui.menu_vis.clamp(0.0, 1.0);
    ui.page_anim = (ui.page_anim + dt / 0.14).min(1.0);

    // Dim behind the menu so text stays readable over bright terrain.
    if a > 0.01 {
        batch.fill([0.0, 0.0, size[0], size[1]], fade(0x66_000000, a));
    }

    let page = ui.menu_page.min(PAGE_NAMES.len() - 1);
    let items = menu_items(ui, page);
    let title = "Xaero's 小地图";
    let mut want_w = batch.text_width(title) + HEAD_BTN_W + 26.0 + PANEL_PAD * 2.0;
    let tabs_w: f32 = PAGE_NAMES
        .iter()
        .map(|n| batch.text_width(n) + 8.0)
        .sum::<f32>();
    want_w = want_w.max(tabs_w + PANEL_PAD * 2.0);
    for it in &items {
        let mut tw = batch.text_width(&it.label) + 28.0;
        if !it.right.is_empty() {
            tw += batch.text_width(&it.right) + 16.0;
        }
        want_w = want_w.max(tw + PANEL_PAD * 2.0);
    }
    let w = want_w
        .max(PANEL_MIN_W)
        .min((size[0] - 8.0).max(PANEL_MIN_W));
    let body_h = items.len() as f32 * (ROW_H + ROW_GAP);
    let h = PANEL_PAD * 2.0 + PANEL_HEAD + TAB_H + 5.0 + body_h;
    let x = ((size[0] - w) * 0.5).round() + (1.0 - anim) * 10.0;
    let y = ((size[1] - h) * 0.5).round().clamp(4.0, (size[1] - h - 4.0).max(4.0));
    ui.panel = [x, y, w, h];

    let cursor = host.cursor();
    // Panel frame
    batch.fill([x, y, w, h], fade(C_BORDER, a));
    batch.fill([x + 1.0, y + 1.0, w - 2.0, h - 2.0], fade(C_BG, a));
    batch.fill([x + 1.0, y + 1.0, w - 2.0, PANEL_HEAD - 1.0], fade(C_HEADER, a));
    batch.fill([x + 1.0, y + PANEL_HEAD, w - 2.0, 1.0], fade(C_DIVIDER, a));
    batch.fill([x + 1.0, y + 1.0, 3.0, PANEL_HEAD - 1.0], fade(C_ACCENT, a));

    // Header title + close button
    batch.text(title, [x + 10.0, y + 7.5], fade(C_TEXT, a), false);
    let close = [x + w - PANEL_PAD - HEAD_BTN_W, y + (PANEL_HEAD - HEAD_BTN_H) * 0.5, HEAD_BTN_W, HEAD_BTN_H];
    ui.close_rect = close;
    let hov = hit(close, cursor, 0.0);
    batch.fill(close, fade(if hov { 0x77_E0_6C_6C } else { 0x33_FF_FF_FF }, a));
    batch.fill([close[0], close[1], close[2], 1.0], fade(0x55_FF_FF_FF, a));
    let cw = batch.text_width("关闭");
    batch.text(
        "关闭",
        [close[0] + (HEAD_BTN_W - cw) * 0.5, close[1] + 3.5],
        fade(C_TEXT, a),
        false,
    );

    // Tabs
    let mut tx = x + PANEL_PAD;
    let ty = y + PANEL_HEAD + 3.0;
    for (i, name) in PAGE_NAMES.iter().enumerate() {
        let tw = batch.text_width(name) + 8.0;
        let r = [tx, ty, tw, TAB_H];
        ui.tabs[i] = r;
        let selected = i == page;
        let hov = hit(r, cursor, 0.0) && ui.menu;
        if selected {
            batch.fill(r, fade(C_TAB_SEL, a));
            batch.fill([r[0], r[1] + r[3] - 1.5, r[2], 1.5], fade(C_ACCENT, a));
        } else if hov {
            batch.fill(r, fade(0x22_FF_FF_FF, a));
        }
        let tc = if selected { C_TEXT } else { C_MUTED };
        batch.text(name, [tx + 4.0, ty + 3.5], fade(tc, a), false);
        tx += tw + 2.0;
    }

    // Rows (slide/fade when switching page)
    let slide = (1.0 - ease_out(ui.page_anim)) * 8.0;
    let row_alpha = a * ui.page_anim.clamp(0.25, 1.0);
    let mut ry = y + PANEL_HEAD + TAB_H + 7.0;
    ui.row_count = 0;
    ui.actions.clear();
    for (k, it) in items.iter().enumerate() {
        if k >= MAX_ROWS {
            break;
        }
        let rect = [x + PANEL_PAD + slide, ry, w - PANEL_PAD * 2.0, ROW_H];
        ui.rows[k] = rect;
        ui.actions.push(it.action);
        ui.row_count += 1;
        let clickable = it.kind != RowKind::Disabled && it.action != Action::None && ui.menu;
        let hov = clickable && hit(rect, cursor, 0.0);
        let bg = match it.kind {
            RowKind::On => C_ROW_ON,
            RowKind::Off | RowKind::Cycle => C_ROW,
            RowKind::Action => C_ROW_ACT,
            RowKind::Disabled => 0,
        };
        if bg != 0 {
            batch.fill(rect, fade(bg, row_alpha));
        }
        if hov {
            batch.fill(rect, fade(C_ROW_HOVER, row_alpha));
        }
        let bar = match it.kind {
            RowKind::On => Some(C_ACCENT),
            RowKind::Cycle => Some(0xFF_8E_C7_FF),
            RowKind::Action => Some(C_ACT_TXT),
            _ => None,
        };
        if let Some(c) = bar {
            batch.fill([rect[0], rect[1], 2.5, rect[3]], fade(c, row_alpha));
        }
        let tc = match it.kind {
            RowKind::Disabled => C_MUTED,
            RowKind::On => C_ON_TXT,
            _ => C_TEXT,
        };
        batch.text(&it.label, [rect[0] + 9.0, rect[1] + 4.0], fade(tc, row_alpha), false);
        if !it.right.is_empty() && it.kind != RowKind::Disabled {
            let rc = match it.kind {
                RowKind::On => C_ON_TXT,
                RowKind::Cycle => C_CYCLE_TXT,
                RowKind::Action => C_ACT_TXT,
                _ => C_MUTED,
            };
            let rw = batch.text_width(&it.right);
            batch.text(
                &it.right,
                [rect[0] + rect[2] - rw - 8.0, rect[1] + 4.0],
                fade(rc, row_alpha),
                false,
            );
        } else if it.kind == RowKind::Disabled && !it.right.is_empty() {
            let rw = batch.text_width(&it.right);
            batch.text(
                &it.right,
                [rect[0] + rect[2] - rw - 8.0, rect[1] + 4.0],
                fade(C_MUTED, row_alpha),
                false,
            );
        }
        ry += ROW_H + ROW_GAP;
    }
    true
}

// ---------------------------------------------------------------------------
// Drawing: waypoint list menu
// ---------------------------------------------------------------------------

fn draw_wp_menu(
    host: &dyn ClientHost,
    batch: &mut dyn mod_api::DrawContext,
    ui: &mut Ui,
    dt: f32,
) -> bool {
    let size = batch.size();
    if ui.wp_menu {
        ui.wp_vis = (ui.wp_vis + dt / 0.16).min(1.0);
    } else {
        ui.wp_vis = (ui.wp_vis - dt / 0.12).max(0.0);
    }
    if ui.wp_vis <= 0.0 && !ui.wp_menu {
        ui.wp_panel = [0.0; 4];
        ui.wp_close = [0.0; 4];
        ui.wp_row_count = 0;
        return false;
    }
    let a = ui.wp_vis.clamp(0.0, 1.0);
    let anim = ease_out(ui.wp_vis);
    if a > 0.01 {
        batch.fill([0.0, 0.0, size[0], size[1]], fade(0x66_000000, a));
    }
    let pages = ((ui.wps.len() + MAX_WP_ROWS - 1) / MAX_WP_ROWS).max(1);
    ui.wp_page = ui.wp_page.min(pages - 1);
    let title = "路径点列表";
    let w = 292.0f32.min((size[0] - 8.0).max(220.0));
    let rows = ui.wps.len().min(MAX_WP_ROWS);
    let h = PANEL_PAD * 2.0 + PANEL_HEAD + rows as f32 * 24.0 + 26.0;
    let x = ((size[0] - w) * 0.5).round() + (1.0 - anim) * 10.0;
    let y = ((size[1] - h) * 0.5).round().clamp(4.0, (size[1] - h - 4.0).max(4.0));
    ui.wp_panel = [x, y, w, h];
    let cursor = host.cursor();

    batch.fill([x, y, w, h], fade(C_BORDER, a));
    batch.fill([x + 1.0, y + 1.0, w - 2.0, h - 2.0], fade(C_BG, a));
    batch.fill([x + 1.0, y + 1.0, w - 2.0, PANEL_HEAD - 1.0], fade(C_HEADER, a));
    batch.fill([x + 1.0, y + PANEL_HEAD, w - 2.0, 1.0], fade(C_DIVIDER, a));
    batch.fill([x + 1.0, y + 1.0, 3.0, PANEL_HEAD - 1.0], fade(C_ACCENT, a));
    batch.text(title, [x + 10.0, y + 7.5], fade(C_TEXT, a), false);

    let close = [x + w - PANEL_PAD - HEAD_BTN_W, y + (PANEL_HEAD - HEAD_BTN_H) * 0.5, HEAD_BTN_W, HEAD_BTN_H];
    ui.wp_close = close;
    let hov = hit(close, cursor, 0.0);
    batch.fill(close, fade(if hov { 0x77_E0_6C_6C } else { 0x33_FF_FF_FF }, a));
    batch.fill([close[0], close[1], close[2], 1.0], fade(0x55_FF_FF_FF, a));
    let cw = batch.text_width("关闭");
    batch.text(
        "关闭",
        [close[0] + (HEAD_BTN_W - cw) * 0.5, close[1] + 3.5],
        fade(C_TEXT, a),
        false,
    );

    ui.wp_row_count = rows;
    let mut ry = y + PANEL_HEAD + 5.0;
    for slot in 0..MAX_WP_ROWS {
        ui.wp_rows[slot] = [0.0; 4];
        ui.wp_color[slot] = [0.0; 4];
        ui.wp_vis_btn[slot] = [0.0; 4];
        ui.wp_name_btn[slot] = [0.0; 4];
        ui.wp_tp_btn[slot] = [0.0; 4];
        ui.wp_del[slot] = [0.0; 4];
    }
    for slot in 0..rows {
        let idx = ui.wp_page * MAX_WP_ROWS + slot;
        let Some(wp) = ui.wps.get(idx).cloned() else {
            break;
        };
        let row = [x + PANEL_PAD, ry, w - PANEL_PAD * 2.0, 22.0];
        ui.wp_rows[slot] = row;
        batch.fill(row, fade(C_ROW, a));
        let swatch = [row[0] + 4.0, row[1] + 4.0, 16.0, 14.0];
        ui.wp_color[slot] = swatch;
        let color = WAYPOINT_COLORS[wp.color % WAYPOINT_COLORS.len()];
        batch.fill(swatch, fade(0xE0_05070A, a));
        batch.fill([swatch[0] + 1.5, swatch[1] + 1.5, swatch[2] - 3.0, swatch[3] - 3.0], fade(color, a));
        batch.text(
            "色",
            [swatch[0] + 2.5, swatch[1] + 3.0],
            fade(0xFF_101010, a),
            false,
        );

        let name = if wp.name.chars().count() > 11 {
            format!("{}…", wp.name.chars().take(10).collect::<String>())
        } else {
            wp.name.clone()
        };
        batch.text(&name, [row[0] + 26.0, row[1] + 2.0], fade(C_TEXT, a), false);
        let sub = format!(
            "X {:.0}  Y {:.0}  Z {:.0}  ·  {}",
            wp.x,
            wp.y,
            wp.z,
            if wp.death { "死亡点" } else { "路径点" }
        );
        let sub_w = batch.text_width(&sub) * 0.75;
        let _ = sub_w;
        batch.text_scaled(
            &sub,
            [row[0] + 26.0, row[1] + 12.0],
            fade(C_MUTED, a),
            false,
            0.75,
        );

        let name_btn = [row[0] + row[2] - 67.0, row[1] + 4.0, 18.0, 14.0];
        ui.wp_name_btn[slot] = name_btn;
        let nhov = hit(name_btn, cursor, 0.0);
        batch.fill(name_btn, fade(if nhov { 0x44_FF_FF_FF } else { 0x24_FF_FF_FF }, a));
        let nw = batch.text_width("名");
        batch.text(
            "名",
            [name_btn[0] + (name_btn[2] - nw) * 0.5, name_btn[1] + 3.0],
            fade(C_CYCLE_TXT, a),
            false,
        );

        let tp_btn = [row[0] + row[2] - 46.0, row[1] + 4.0, 20.0, 14.0];
        ui.wp_tp_btn[slot] = tp_btn;
        let thov = hit(tp_btn, cursor, 0.0);
        batch.fill(tp_btn, fade(if thov { 0x44_77_C8FF } else { 0x22_4E_A1_FF }, a));
        let tw = batch.text_width("传");
        batch.text(
            "传",
            [tp_btn[0] + (tp_btn[2] - tw) * 0.5, tp_btn[1] + 3.0],
            fade(0xFF_9C_D6_FF, a),
            false,
        );

        let vis = [row[0] + row[2] - 101.0, row[1] + 4.0, 31.0, 14.0];
        ui.wp_vis_btn[slot] = vis;
        let vhov = hit(vis, cursor, 0.0);
        batch.fill(vis, fade(if vhov { 0x44_FF_FF_FF } else { 0x24_FF_FF_FF }, a));
        let vtxt = if wp.visible { "可见" } else { "隐藏" };
        let vw = batch.text_width(vtxt);
        batch.text(
            vtxt,
            [vis[0] + (vis[2] - vw) * 0.5, vis[1] + 3.0],
            fade(if wp.visible { C_ON_TXT } else { C_MUTED }, a),
            false,
        );

        let del = [row[0] + row[2] - 24.0, row[1] + 4.0, 20.0, 14.0];
        ui.wp_del[slot] = del;
        let dhov = hit(del, cursor, 0.0);
        batch.fill(del, fade(if dhov { 0x88_C04040 } else { 0x33_FF_6655 }, a));
        let dw = batch.text_width("删");
        batch.text(
            "删",
            [del[0] + (del[2] - dw) * 0.5, del[1] + 3.0],
            fade(0xFF_FFB0A8, a),
            false,
        );
        ry += 24.0;
    }
    if ui.wps.is_empty() {
        batch.text(
            "还没有路径点，点击下方添加",
            [x + PANEL_PAD + 4.0, y + PANEL_HEAD + 12.0],
            fade(C_MUTED, a),
            false,
        );
    }

    // Footer: add button + page controls
    let fy = y + h - PANEL_PAD - 17.0;
    let add_w = (w - PANEL_PAD * 2.0 - 74.0).max(100.0);
    let add = [x + PANEL_PAD, fy, add_w, 17.0];
    ui.wp_add_btn = add;
    let hov = hit(add, cursor, 0.0);
    batch.fill(add, fade(if hov { 0x3A_5A_3E } else { C_ROW_ACT }, a));
    batch.fill([add[0], add[1], 2.5, add[3]], fade(C_ACT_TXT, a));
    let atxt = "＋ 添加路径点（自定义名称）";
    let aw = batch.text_width(atxt);
    batch.text(
        atxt,
        [add[0] + (add[2] - aw) * 0.5, add[1] + 4.5],
        fade(C_ACT_TXT, a),
        false,
    );
    let prev = [x + w - PANEL_PAD - 70.0, fy, 20.0, 17.0];
    let next = [x + w - PANEL_PAD - 22.0, fy, 22.0, 17.0];
    ui.wp_prev = prev;
    ui.wp_next = next;
    let prev_hov = hit(prev, cursor, 0.0) && ui.wp_page > 0;
    let next_hov = hit(next, cursor, 0.0) && ui.wp_page + 1 < pages;
    batch.fill(prev, fade(if prev_hov { 0x44_FF_FF_FF } else { 0x22_FF_FF_FF }, a));
    batch.fill(next, fade(if next_hov { 0x44_FF_FF_FF } else { 0x22_FF_FF_FF }, a));
    let lw = batch.text_width("‹");
    let rw = batch.text_width("›");
    batch.text("‹", [prev[0] + (20.0 - lw) * 0.5, prev[1] + 4.5], fade(C_TEXT, a), false);
    batch.text("›", [next[0] + (22.0 - rw) * 0.5, next[1] + 4.5], fade(C_TEXT, a), false);
    let pg = format!("{}/{}", ui.wp_page + 1, pages);
    let pgw = batch.text_width(&pg);
    batch.text(
        &pg,
        [prev[0] + 20.0 + (28.0 - pgw) * 0.5, fy + 4.5],
        fade(C_MUTED, a),
        false,
    );
    true
}

// ---------------------------------------------------------------------------
// Drawing: full-screen world map
// ---------------------------------------------------------------------------

fn block_map_base_color(raw: &str) -> u32 {
    let base = raw.split('[').next().unwrap_or(raw);
    let path = base.rsplit(':').next().unwrap_or(base);
    let fixed = match path {
        "grass_block" | "moss_block" | "moss_carpet" | "flowering_azalea" | "azalea" => 0x6FA84A,
        "tall_grass" | "short_grass" | "grass" | "fern" | "large_fern" | "vine" | "lily_pad" => 0x5F9A3E,
        "dirt" | "coarse_dirt" | "rooted_dirt" | "podzol" | "farmland" | "dirt_path" | "mud" | "muddy_mangrove_roots" => 0x7A5A3A,
        "clay" => 0x9AA0A6,
        "gravel" => 0x8A8580,
        "sand" | "sandstone" | "cut_sandstone" | "smooth_sandstone" | "chiseled_sandstone" => 0xDCCF8C,
        "red_sand" | "red_sandstone" | "cut_red_sandstone" | "smooth_red_sandstone" | "chiseled_red_sandstone" => 0xB86A3E,
        "terracotta" | "red_terracotta" | "orange_terracotta" | "yellow_terracotta" | "brown_terracotta" | "white_terracotta" | "light_gray_terracotta" => 0xA66A4A,
        "stone" | "smooth_stone" | "stone_bricks" | "cobblestone" | "mossy_cobblestone" | "andesite" | "diorite" | "polished_andesite" | "polished_diorite" | "cobbled_deepslate" | "stonecutter" => 0x8A8D8F,
        "granite" | "polished_granite" => 0x9A6A5A,
        "deepslate" | "polished_deepslate" | "deepslate_bricks" | "deepslate_tiles" | "reinforced_deepslate" => 0x4A4A52,
        "tuff" | "polished_tuff" | "tuff_bricks" | "chiseled_tuff" => 0x6E6E64,
        "bedrock" => 0x222222,
        "obsidian" | "crying_obsidian" => 0x1A1426,
        "nether_portal" => 0x7A2AA8,
        "water" | "bubble_column" | "water_cauldron" => 0x3F66D8,
        "lava" | "lava_cauldron" => 0xE07A1A,
        "magma_block" => 0x8A3A1A,
        "snow" | "snow_block" | "powder_snow" | "snow_layer" => 0xE8F0F5,
        "ice" | "packed_ice" | "frosted_ice" | "blue_ice" => 0xA8B8C8,
        "netherrack" => 0x7A2A2A,
        "soul_sand" | "soul_soil" => 0x4A3A2E,
        "basalt" | "smooth_basalt" | "polished_basalt" | "blackstone" | "polished_blackstone" | "gilded_blackstone" | "polished_blackstone_bricks" | "chiseled_polished_blackstone" => 0x3A3A40,
        "crimson_nylium" | "crimson_wart_block" | "red_mushroom_block" | "red_mushroom" => 0x8A2A2A,
        "warped_nylium" | "warped_wart_block" | "warped_roots" | "nether_sprouts" => 0x1F7A6A,
        "crimson_stem" | "stripped_crimson_stem" | "crimson_hyphae" | "stripped_crimson_hyphae" | "crimson_planks" => 0x6A2A3A,
        "warped_stem" | "stripped_warped_stem" | "warped_hyphae" | "stripped_warped_hyphae" | "warped_planks" => 0x2A6A6A,
        "end_stone" | "end_stone_bricks" => 0xD8D8A8,
        "purpur_block" | "purpur_pillar" | "purpur_slab" | "purpur_stairs" => 0xA87AA8,
        "chorus_plant" | "chorus_flower" => 0x6A5A7A,
        "prismarine" | "prismarine_bricks" | "prismarine_slab" | "prismarine_stairs" => 0x5A9A8A,
        "dark_prismarine" => 0x2E5A4E,
        "sea_lantern" | "glowstone" | "shroomlight" => 0xD8CC8A,
        "hay_block" | "pumpkin" | "carved_pumpkin" | "jack_o_lantern" | "melon" => 0xC28A2E,
        "bricks" | "brick_slab" | "brick_stairs" => 0x9A5A4A,
        "mud_bricks" | "packed_mud" => 0x6A5548,
        _ => 0,
    };
    if fixed != 0 {
        return fixed;
    }
    // Logs and leaves by suffix.
    if path.ends_with("_log") || path.ends_with("_wood") || path.ends_with("_stem") || path.ends_with("_hyphae") {
        return 0x6B5435;
    }
    if path.ends_with("_leaves") {
        return if path.starts_with("birch") {
            0x7AA84A
        } else if path.starts_with("spruce") || path.starts_with("dark_oak") || path.starts_with("pine") {
            0x335A2E
        } else if path.starts_with("cherry") || path.starts_with("azalea") {
            0xC77AA0
        } else {
            0x4F7F32
        };
    }
    if path.ends_with("_planks") || path.ends_with("_slab") || path.ends_with("_stairs") || path.ends_with("_fence") {
        if path.starts_with("oak") || path.starts_with("birch") || path.starts_with("bamboo") {
            return 0xB08A50;
        }
        if path.starts_with("spruce") || path.starts_with("dark_oak") {
            return 0x6B4A2E;
        }
        return 0x9A7A50;
    }
    if path.contains("flower") || path == "poppy" || path == "rose_bush" || path == "pink_petals" {
        return 0xAA4A4A;
    }
    if path == "dandelion" || path == "sunflower" || path == "torchflower" {
        return 0xD8C83A;
    }
    if path.contains("glass") {
        return 0xBFD8E0;
    }
    if path.contains("copper") {
        return if path.starts_with("oxidized") { 0x4E9A8A } else if path.starts_with("weathered") { 0x6A8A6A } else { 0xB86A4A };
    }
    if path.contains("wool") || path.contains("carpet") || path.contains("concrete") {
        return 0xB8B0A8;
    }
    if path.contains("coral") || path.contains("kelp") || path.contains("seagrass") {
        return 0x5A8AA8;
    }
    if path == "dripstone_block" || path == "pointed_dripstone" {
        return 0x8A6A5A;
    }
    if path.contains("sculk") {
        return 0x1E3A4A;
    }
    // Stable earth-tone fallback for modded/unknown blocks.
    let mut h: u32 = 2166136261;
    for b in path.bytes() {
        h ^= u32::from(b);
        h = h.wrapping_mul(16777619);
    }
    const FALLBACK: [u32; 12] = [
        0x6F8A5A, 0x7A6A4A, 0x8A8A80, 0x5A6A4A, 0x8A6A5A, 0x6A7A6A, 0x7A5A4A, 0x5A6A7A, 0x7A7A6A,
        0x6A5A6A, 0x8A7A5A, 0x4A5A4A,
    ];
    FALLBACK[(h as usize) % FALLBACK.len()]
}

fn map_cache_refresh(host: &dyn ClientHost, ui: &mut Ui, cols: usize, rows: usize, cell: f32, now: u64) {
    let step = MAP_STEPS[ui.map_zoom.min(MAP_STEPS.len() - 1)];
    let cx_i = ui.map_cx.floor() as i32;
    let cz_i = ui.map_cz.floor() as i32;
    let same_key = ui.map.key.0 == cx_i
        && ui.map.key.1 == cz_i
        && ui.map.key.2 == step
        && ui.map.key.3 == ui.dim
        && ui.map.key.4 == cols
        && ui.map.key.5 == rows;
    let since = now.saturating_sub(ui.map.refreshed_ms);
    if same_key {
        let wait = if ui.map.valid { 900 } else { 350 };
        if ui.map.refreshed_ms != 0 && since < wait {
            ui.map.cols = cols;
            ui.map.rows = rows;
            ui.map.cell = cell;
            return;
        }
    }
    ui.map.key = (cx_i, cz_i, step, ui.dim.clone(), cols, rows);
    ui.map.cols = cols;
    ui.map.rows = rows;
    ui.map.cell = cell;
    ui.map.step = step;
    ui.map.refreshed_ms = now;
    let mut columns = Vec::with_capacity(cols * rows);
    let wx0 = ui.map_cx - cols as f64 * step as f64 * 0.5;
    let wz0 = ui.map_cz - rows as f64 * step as f64 * 0.5;
    for row in 0..rows {
        for col in 0..cols {
            let wx = wx0 + (col as f64 + 0.5) * step as f64;
            let wz = wz0 + (row as f64 + 0.5) * step as f64;
            columns.push((wx.floor() as i32, wz.floor() as i32));
        }
    }
    let Ok(data) = host.client_read_columns(&columns, Heightmap::WorldSurface, (1, 0)) else {
        ui.map.valid = false;
        return;
    };
    if data.blocks.len() < cols * rows {
        ui.map.valid = false;
        return;
    }
    // Resolve palette map colours once per refresh (usually < 80 states).
    // The SDK build pinned by this mod does not yet expose MapColor.getColorFromPackedId,
    // so use the vanilla map-colour table for common surface blocks and a stable
    // earth-tone fallback for unknown/modded blocks.
    let mut palette_colors: Vec<[u32; 3]> = Vec::with_capacity(data.palette.len());
    for state in &data.palette {
        let name = host.block_state_string(*state).unwrap_or_default();
        let base = block_map_base_color(&name);
        let mut arr = [0xFF_14181E_u32; 3];
        for (b, slot) in arr.iter_mut().enumerate() {
            let f = [0.72f32, 0.88, 1.0][b];
            let r = (((base >> 16) & 0xFF) as f32 * f).round() as u32;
            let g = (((base >> 8) & 0xFF) as f32 * f).round() as u32;
            let bl = ((base & 0xFF) as f32 * f).round() as u32;
            *slot = (0xFF << 24) | (r.min(255) << 16) | (g.min(255) << 8) | bl.min(255);
        }
        palette_colors.push(arr);
    }
    let mut pixels = vec![0xFF_10141A_u32; cols * rows];
    let mut heights = vec![None; cols * rows];
    for row in 0..rows {
        for col in 0..cols {
            let i = row * cols + col;
            let Some(height) = data.bases.get(i).copied().flatten() else {
                heights[i] = None;
                pixels[i] = 0xFF_12161C;
                continue;
            };
            heights[i] = Some(height);
            let state_idx = data.blocks[i] as usize;
            let colors = palette_colors
                .get(state_idx)
                .copied()
                .unwrap_or([0xFF_14181E; 3]);
            let north = if row > 0 {
                data.bases.get((row - 1) * cols + col).and_then(|v| *v).unwrap_or(height)
            } else {
                height
            };
            let wx = wx0 + (col as f64 + 0.5) * step as f64;
            let wz = wz0 + (row as f64 + 0.5) * step as f64;
            let parity = if ((wx.floor() as i32 + wz.floor() as i32) & 1) == 0 {
                0.0
            } else {
                1.0
            };
            let diff = f64::from(height - north) * 0.8 + (parity - 0.5) * 0.4;
            let shade = if diff > 0.6 {
                2
            } else if diff < -0.6 {
                0
            } else {
                1
            };
            pixels[i] = colors[shade];
        }
    }
    ui.map.pixels = pixels;
    ui.map.heights = heights;
    ui.map.cols = cols;
    ui.map.rows = rows;
    ui.map.step = step;
    ui.map.cell = cell;
    ui.map.valid = true;
}

fn draw_full_map(
    host: &dyn ClientHost,
    batch: &mut dyn mod_api::DrawContext,
    ui: &mut Ui,
    pos: [f64; 3],
    yaw: f32,
    now: u64,
    dt: f32,
) -> bool {
    let size = batch.size();
    if ui.map_open {
        ui.map_vis = (ui.map_vis + dt / 0.18).min(1.0);
    } else {
        ui.map_vis = (ui.map_vis - dt / 0.14).max(0.0);
    }
    if ui.map_vis <= 0.0 && !ui.map_open {
        ui.map_panel = [0.0; 4];
        ui.map_rect = [0.0; 4];
        ui.map_drag = false;
        return false;
    }
    let a = ui.map_vis.clamp(0.0, 1.0);
    let anim = ease_out(ui.map_vis);
    if a > 0.01 {
        batch.fill([0.0, 0.0, size[0], size[1]], fade(0xCC_080C12, a));
    }
    let pw = (size[0] * 0.94).clamp(260.0, (size[0] - 6.0).max(260.0));
    let ph = (size[1] * 0.90).clamp(150.0, (size[1] - 6.0).max(150.0));
    let px = ((size[0] - pw) * 0.5).round();
    let py = ((size[1] - ph) * 0.5).round() + (1.0 - anim) * 8.0;
    ui.map_panel = [px, py, pw, ph];
    let cursor = host.cursor();

    batch.fill([px, py, pw, ph], fade(C_BORDER, a));
    batch.fill([px + 1.0, py + 1.0, pw - 2.0, ph - 2.0], fade(C_BG, a));
    batch.fill([px + 1.0, py + 1.0, pw - 2.0, 22.0], fade(C_HEADER, a));
    batch.fill([px + 1.0, py + 22.0, pw - 2.0, 1.0], fade(C_DIVIDER, a));
    batch.fill([px + 1.0, py + 1.0, 3.0, 21.0], fade(C_ACCENT, a));
    batch.text(
        "Xaero's 小地图  ·  世界地图",
        [px + 10.0, py + 7.0],
        fade(C_TEXT, a),
        false,
    );
    let close = [px + pw - PANEL_PAD - HEAD_BTN_W, py + 3.5, HEAD_BTN_W, HEAD_BTN_H];
    ui.map_close = close;
    let hov = hit(close, cursor, 0.0);
    batch.fill(close, fade(if hov { 0x77_E0_6C_6C } else { 0x33_FF_FF_FF }, a));
    batch.fill([close[0], close[1], close[2], 1.0], fade(0x55_FF_FF_FF, a));
    let cw = batch.text_width("关闭");
    batch.text(
        "关闭",
        [close[0] + (HEAD_BTN_W - cw) * 0.5, close[1] + 3.5],
        fade(C_TEXT, a),
        false,
    );

    // Footer buttons: [居中] [−] [缩放 2格/格] [+] [＋路径点] [路径点]
    let fy = py + ph - PANEL_PAD - 16.0;
    let mut bx = px + PANEL_PAD;
    let btn = |batch: &dyn mod_api::DrawContext, text: &str| -> f32 {
        batch.text_width(text) + 12.0
    };
    let labels = ["居中", "−", "＋", "＋路径点", "路径点"];
    let widths: [f32; 5] = std::array::from_fn(|i| btn(batch, labels[i]));
    let rects: Vec<[f32; 4]> = widths
        .iter()
        .map(|w| {
            let r = [bx, fy, *w, 16.0];
            bx += *w + 4.0;
            r
        })
        .collect();
    ui.map_center_btn = rects[0];
    ui.map_zoom_out = rects[1];
    ui.map_zoom_in = rects[2];
    ui.map_add_btn = rects[3];
    ui.map_wp_btn = rects[4];
    for (i, text) in [labels[0], labels[1], labels[2], labels[3], labels[4]].iter().enumerate() {
        let r = rects[i];
        let hov = hit(r, cursor, 0.0);
        batch.fill(r, fade(if hov { 0x3A_5A_3E } else { C_ROW_ACT }, a));
        batch.fill([r[0], r[1], r[2], 1.0], fade(0x44_FF_FF_FF, a));
        let tw = batch.text_width(text);
        batch.text(
            text,
            [r[0] + (r[2] - tw) * 0.5, r[1] + 4.0],
            fade(if i == 3 { C_ACT_TXT } else { C_TEXT }, a),
            false,
        );
    }
    let zoom_text = format!(
        "缩放: {}  ·  拖动平移  ·  当前: {}",
        MAP_ZOOM_NAMES[ui.map_zoom.min(MAP_ZOOM_NAMES.len() - 1)],
        biome_cn(ui.biome_id.as_deref().unwrap_or("minecraft:plains"))
    );
    let zw = batch.text_width(&zoom_text);
    let fx = px + pw - PANEL_PAD - zw;
    if fx > bx + 2.0 {
        batch.text(&zoom_text, [fx, fy + 4.0], fade(C_MUTED, a), false);
    }

    // Map viewport geometry
    let avail = [px + 7.0, py + 27.0, pw - 14.0, ph - 27.0 - 23.0];
    let mut cell = 2.0f32;
    if (avail[2] / 2.0) * (avail[3] / 2.0) > MAX_MAP_CELLS as f32 {
        cell = 3.0;
    }
    if (avail[2] / 3.0) * (avail[3] / 3.0) > MAX_MAP_CELLS as f32 {
        cell = 4.0;
    }
    let cols = ((avail[2] / cell).floor() as usize)
        .clamp(12, MAX_MAP_COLS)
        .min((MAX_MAP_CELLS / 12).max(12));
    let rows = ((avail[3] / cell).floor() as usize).clamp(8, MAX_MAP_ROWS);
    let mut cols = cols;
    while cols * rows > MAX_MAP_CELLS && cols > 12 {
        cols -= 1;
    }
    let mw = cols as f32 * cell;
    let mh = rows as f32 * cell;
    let mx = (avail[0] + (avail[2] - mw) * 0.5).round();
    let my = (avail[1] + (avail[3] - mh) * 0.5).round();
    ui.map_rect = [mx, my, mw, mh];
    ui.map_cols = cols;
    ui.map_rows = rows;
    ui.map_cell = cell;

    map_cache_refresh(host, ui, cols, rows, cell, now);

    // Outer map frame & background
    batch.fill([mx - 2.0, my - 2.0, mw + 4.0, mh + 4.0], fade(0xFF_05070A, a));
    batch.fill([mx - 1.0, my - 1.0, mw + 2.0, mh + 2.0], fade(0xFF_33404F, a));
    batch.fill([mx, my, mw, mh], fade(0xFF_10141A, a));

    if ui.map.valid && ui.map.pixels.len() == cols * rows {
        let mut tris: Vec<[GuiVertex; 3]> = Vec::with_capacity(cols * 8 + 64);
        let alpha = a;
        // Merge equal-coloured neighbouring cells into one horizontal quad: the terrain
        // palette is low-cardinality, so this cuts the per-frame triangle count sharply
        // on high-DPI mobile screens without changing a single pixel.
        for row in 0..rows {
            let y0 = my + row as f32 * cell;
            let base = row * cols;
            let mut col = 0usize;
            while col < cols {
                let color = ui.map.pixels[base + col];
                let mut end = col + 1;
                while end < cols && ui.map.pixels[base + end] == color {
                    end += 1;
                }
                let x0 = mx + col as f32 * cell;
                let x1 = mx + end as f32 * cell;
                tri_quad(&mut tris, x0, y0, x1 - x0, cell, fade(color, alpha));
                col = end;
            }
        }
        // Chunk grid lines (world x/z multiples of 16).
        if ui.chunk_grid {
            let step = ui.map.step.max(1);
            let wx0 = ui.map_cx - cols as f64 * step as f64 * 0.5;
            let wz0 = ui.map_cz - rows as f64 * step as f64 * 0.5;
            let grid_color = fade(0x60_FFFFFF, alpha);
            let first_x = (wx0 / 16.0).ceil() as i32 * 16;
            let mut wx = first_x as f64;
            while wx < wx0 + cols as f64 * step as f64 {
                let px_off = ((wx - wx0) / step as f64 * f64::from(cell)) as f32;
                let gx = mx + px_off;
                tri_quad(&mut tris, gx - 0.35, my, 0.7, mh, grid_color);
                wx += 16.0;
            }
            let first_z = (wz0 / 16.0).ceil() as i32 * 16;
            let mut wz = first_z as f64;
            while wz < wz0 + rows as f64 * step as f64 {
                let py_off = ((wz - wz0) / step as f64 * f64::from(cell)) as f32;
                let gy = my + py_off;
                tri_quad(&mut tris, mx, gy - 0.35, mw, 0.7, grid_color);
                wz += 16.0;
            }
        }
        // World-to-screen mapping for overlays.
        let step = ui.map.step.max(1) as f64;
        let px_per_block = f64::from(cell) / step;
        let map_to_screen = |wx: f64, wz: f64| -> [f32; 2] {
            [
                mx + ((wx - (ui.map_cx - cols as f64 * step * 0.5)) * px_per_block) as f32,
                my + ((wz - (ui.map_cz - rows as f64 * step * 0.5)) * px_per_block) as f32,
            ]
        };
        let inside = |p: [f32; 2]| -> bool {
            p[0] >= mx + 1.0 && p[0] <= mx + mw - 1.0 && p[1] >= my + 1.0 && p[1] <= my + mh - 1.0
        };
        // Entity icons on the full map (vanilla heads / mob models).
        enum FullIcon {
            Head(ItemKey, f32),
            Model(String, f32),
        }
        let mut map_icons: Vec<(f32, f32, FullIcon)> = Vec::new();
        let mut map_radar_tris: Vec<[GuiVertex; 3]> = Vec::new();
        let mut map_icon_count = 0usize;
        if ui.radar {
            for e in &ui.entities {
                if e.kind == "minecraft:player" && e.distance < 0.8 {
                    continue;
                }
                let Some(color) = entity_dot_color(ui, &e.kind) else {
                    continue;
                };
                let p = map_to_screen(e.position[0], e.position[2]);
                if !inside(p) {
                    continue;
                }
                let is_item = e.kind == "minecraft:item" || e.kind.ends_with(":item");
                let is_non_living = is_item || is_other_entity(&e.kind);
                if !is_non_living && map_icon_count < 24 {
                    if let Some(key) = head_key_for_kind(host, &e.kind) {
                        map_icons.push((p[0], p[1], FullIcon::Head(key, 14.0)));
                        map_icon_count += 1;
                        continue;
                    }
                    map_icons.push((p[0], p[1], FullIcon::Model(e.kind.clone(), 14.0)));
                    map_icon_count += 1;
                    continue;
                }
                let is_player = e.kind == "minecraft:player";
                let s = if is_player { 4.4 } else { 3.2 };
                tri_quad(&mut map_radar_tris, p[0] - s, p[1] - s, s * 2.0, s * 2.0, fade(0xE0_05080C, alpha));
                let inner = if is_player { 3.0 } else { 1.8 };
                tri_quad(
                    &mut map_radar_tris,
                    p[0] - inner,
                    p[1] - inner,
                    inner * 2.0,
                    inner * 2.0,
                    fade(if is_player { 0xFF_5AB4FF } else { color }, alpha),
                );
            }
        }
        tris.extend(map_radar_tris.into_iter().rev());
        // Waypoints on the full map.
        let mut wp_labels: Vec<(String, [f32; 2], u32)> = Vec::new();
        if ui.show_wps {
            for w in &ui.wps {
                if !w.visible || w.dim != ui.dim {
                    continue;
                }
                let p = map_to_screen(w.x, w.z);
                if !inside(p) {
                    continue;
                }
                let color = WAYPOINT_COLORS[w.color % WAYPOINT_COLORS.len()];
                tri_diamond(&mut tris, p[0], p[1], 5.2, fade(0xF0_05070A, alpha));
                tri_diamond(&mut tris, p[0], p[1], 3.7, fade(color, alpha));
                if ui.wp_labels {
                    let dist = format_dist(w.x - pos[0], w.y - pos[1], w.z - pos[2]);
                    let text = if ui.wp_distance {
                        format!("{} {}", w.name, dist)
                    } else {
                        w.name.clone()
                    };
                    wp_labels.push((text, p, color));
                }
            }
        }
        // Player arrow.
        let pp = map_to_screen(pos[0], pos[2]);
        if inside(pp) {
            let (s, c) = yaw.to_radians().sin_cos();
            // North-up map: yaw 0 faces south (+Z = screen down).
            let f = [-s as f32, c as f32];
            let r = [-f[1], f[0]];
            let arrow = |scale: f32| -> [[f32; 2]; 3] {
                [
                    [pp[0] + f[0] * 7.0 * scale, pp[1] + f[1] * 7.0 * scale],
                    [pp[0] - f[0] * 3.8 * scale + r[0] * 4.2 * scale, pp[1] - f[1] * 3.8 * scale + r[1] * 4.2 * scale],
                    [pp[0] - f[0] * 3.8 * scale - r[0] * 4.2 * scale, pp[1] - f[1] * 3.8 * scale - r[1] * 4.2 * scale],
                ]
            };
            tri_triangle(&mut tris, arrow(1.35), fade(0xF0_05070A, alpha));
            tri_triangle(&mut tris, arrow(1.0), fade(0xFF_FFFFFF, alpha));
            tri_triangle(
                &mut tris,
                [
                    [pp[0] + f[0] * 3.4, pp[1] + f[1] * 3.4],
                    [pp[0] - f[0] * 1.8 + r[0] * 2.0, pp[1] - f[1] * 1.8 + r[1] * 2.0],
                    [pp[0] - f[0] * 1.8 - r[0] * 2.0, pp[1] - f[1] * 1.8 - r[1] * 2.0],
                ],
                fade(0xFF_4EA1FF, alpha),
            );
        }
        if !tris.is_empty() {
            batch.triangles(&tris);
        }
        for (ix, iy, icon) in map_icons.into_iter().rev() {
            match icon {
                FullIcon::Head(key, sz) => {
                    batch.fill([ix - sz * 0.5 - 1.0, iy - sz * 0.5 - 1.0, sz + 2.0, sz + 2.0], fade(0x88_000000, alpha));
                    batch.item(key, [ix - sz * 0.5, iy - sz * 0.5], sz);
                }
                FullIcon::Model(kind, sz) => {
                    let r = [ix - sz * 0.5, iy - sz * 0.5, ix + sz * 0.5, iy + sz * 0.5];
                    batch.fill([r[0], r[1], sz, sz], fade(0x66_000000, alpha));
                    let view = GuiEntityView::new(r, sz * 0.68, 0.0, GuiEntityLook::Turned { yaw: 0.0, pitch: 0.0 });
                    let _ = batch.entity(&GuiEntity::kind(kind), view);
                }
            }
        }
        for (text, p, _color) in wp_labels {
            let tw = batch.text_width(&text);
            let lx = (p[0] + 6.0).clamp(mx + 2.0, (mx + mw - tw - 3.0).max(mx + 2.0));
            let ly = (p[1] - 5.0).clamp(my + 1.0, (my + mh - 10.0).max(my + 1.0));
            batch.text(&text, [lx + 1.0, ly + 1.0], fade(0xD0_000000, alpha), false);
            batch.text(&text, [lx, ly], fade(0xFF_FFFFFF, alpha), false);
        }
    } else {
        let msg = "正在读取地形…";
        let tw = batch.text_width(msg);
        batch.text(
            msg,
            [mx + (mw - tw) * 0.5, my + (mh - 10.0) * 0.5],
            fade(C_MUTED, a),
            false,
        );
    }
    true
}

// ---------------------------------------------------------------------------
// Drawing entry
// ---------------------------------------------------------------------------

fn draw(host: &dyn ClientHost, event: &mut GuiRenderPostEvent<'_>) {
    let now = host.millis();
    let size = event.batch.size();
    *lock(&HUD_SIZE) = size;
    let dead = event.gui_hidden || !host.playing() || screen_up(host) || size[0] <= 0.0 || size[1] <= 0.0;
    if dead {
        with_ui(|ui| {
            ui.hud_map_rect = [0.0; 4];
            ui.drawn_ms = 0;
            ui.last_ms = now;
            ui.touch_id = None;
            ui.map_drag = false;
        });
        return;
    }
    let Some((pos, yaw, _alive)) = player_view(host) else {
        return;
    };
    with_ui(|ui| {
        let dt = if ui.last_ms == 0 {
            0.0
        } else {
            now.saturating_sub(ui.last_ms).min(100) as f32 / 1000.0
        };
        ui.last_ms = now;
        ui.drawn_ms = now;
        ui.hud_size = size;
        draw_minimap_overlay(host, event.batch, ui, pos, yaw, now);
        let menu_drawn = draw_settings_menu(host, event.batch, ui, dt);
        let wp_drawn = if !menu_drawn {
            draw_wp_menu(host, event.batch, ui, dt)
        } else {
            false
        };
        if !menu_drawn && !wp_drawn {
            draw_full_map(host, event.batch, ui, pos, yaw, now, dt);
        }
        // Toast (e.g. waypoint added / cleared)
        if now < ui.toast_until && !ui.toast.is_empty() {
            let msg = ui.toast.clone();
            let tw = event.batch.text_width(&msg);
            let bw = tw + 18.0;
            let bh = 20.0;
            let bx = ((size[0] - bw) * 0.5).round();
            let by = (size[1] * 0.72).round();
            event.batch.fill([bx, by, bw, bh], 0xE0_14202E);
            event.batch.fill([bx, by, 2.5, bh], 0xFF_4EA1FF);
            event.batch.text(&msg, [bx + 10.0, by + 6.0], 0xFF_EA_F2FF, false);
        }
    });
}

// ---------------------------------------------------------------------------
// Actions
// ---------------------------------------------------------------------------

fn set_toast(ui: &mut Ui, now: u64, text: &str) {
    ui.toast = text.to_owned();
    ui.toast_until = now.saturating_add(1600);
}

fn close_overlays(ui: &mut Ui) {
    ui.menu = false;
    ui.wp_menu = false;
    ui.map_open = false;
    ui.map_drag = false;
    ui.touch_id = None;
}

fn toggle_menu(ui: &mut Ui, page: Option<usize>) {
    if ui.hidden || !ui.enabled {
        close_overlays(ui);
        return;
    }
    ui.wp_menu = false;
    ui.map_open = false;
    ui.menu = !ui.menu;
    if ui.menu {
        if let Some(p) = page {
            if p != ui.menu_page {
                ui.menu_page = p;
                ui.page_anim = 0.0;
            }
        }
    }
}

fn open_wp_menu(ui: &mut Ui) {
    if ui.hidden || !ui.enabled {
        return;
    }
    ui.menu = false;
    ui.map_open = false;
    ui.wp_menu = true;
    ui.wp_page = 0;
}

fn open_full_map(ui: &mut Ui, pos: [f64; 3], dim: &str) {
    if ui.hidden || !ui.enabled {
        return;
    }
    ui.menu = false;
    ui.wp_menu = false;
    ui.map_open = true;
    ui.map_cx = pos[0];
    ui.map_cz = pos[2];
    ui.map_zoom = 1;
    ui.map_drag = false;
    if ui.map_dim_key() != dim {
        ui.map.valid = false;
    }
}

fn player_height_at(ui: &Ui, pos: [f64; 3]) -> f64 {
    let step = MAP_STEPS[ui.map_zoom.min(MAP_STEPS.len() - 1)];
    let idx_row = ui.map_rows / 2;
    let idx_col = ui.map_cols / 2;
    let i = idx_row * ui.map_cols + idx_col;
    if ui.map.valid && ui.map.step == step {
        if let Some(Some(h)) = ui.map.heights.get(i).copied() {
            return f64::from(h - 1);
        }
    }
    pos[1].floor()
}

impl Ui {
    fn map_dim_key(&self) -> &str {
        &self.dim
    }
}

fn perform_action(
    host: &mut dyn ClientHost,
    ui: &mut Ui,
    action: Action,
    now: u64,
    pos: [f64; 3],
) {
    match action {
        Action::None => return,
        Action::ToggleEnabled => {
            ui.enabled = !ui.enabled;
            if !ui.enabled {
                close_overlays(ui);
            }
        }
        Action::CycleCorner => ui.corner = (ui.corner + 1) % CORNER_NAMES.len(),
        Action::CycleSize => ui.size_idx = (ui.size_idx + 1) % SIZES.len(),
        Action::ToggleRound => ui.round = !ui.round,
        Action::CycleZoom => ui.zoom = next_preset_zoom(ui.current_zoom()),
        Action::ToggleRotate => ui.rotate = !ui.rotate,
        Action::ToggleCoords => ui.coords = !ui.coords,
        Action::ToggleBiome => ui.biome = !ui.biome,
        Action::CycleOutline => ui.outline = (ui.outline + 1) % OUTLINE_NAMES.len(),
        Action::ToggleRadar => ui.radar = !ui.radar,
        Action::ToggleRadarPlayers => {
            if ui.radar {
                ui.radar_players = !ui.radar_players;
            }
        }
        Action::ToggleRadarHostile => {
            if ui.radar {
                ui.radar_hostile = !ui.radar_hostile;
            }
        }
        Action::ToggleRadarNeutral => {
            if ui.radar {
                ui.radar_neutral = !ui.radar_neutral;
            }
        }
        Action::ToggleRadarPassive => {
            if ui.radar {
                ui.radar_passive = !ui.radar_passive;
            }
        }
        Action::ToggleRadarItems => {
            if ui.radar {
                ui.radar_items = !ui.radar_items;
            }
        }
        Action::ToggleRadarOther => {
            if ui.radar {
                ui.radar_other = !ui.radar_other;
            }
        }
        Action::ToggleWaypoints => ui.show_wps = !ui.show_wps,
        Action::ToggleWpLabels => ui.wp_labels = !ui.wp_labels,
        Action::ToggleWpDistance => ui.wp_distance = !ui.wp_distance,
        Action::ToggleDeathWp => ui.death_wps = !ui.death_wps,
        Action::AddWpHere => {
            let dim = if ui.dim.is_empty() {
                "minecraft:overworld".to_owned()
            } else {
                ui.dim.clone()
            };
            begin_add_prompt(host, ui, pos[0], pos[1], pos[2], dim, now);
            return;
        }
        Action::OpenWpList => {
            open_wp_menu(ui);
            return;
        }
        Action::ClearWps => {
            ui.wps.clear();
            ui.wp_page = 0;
            set_toast(ui, now, "已清空路径点");
        }
        Action::OpenMap => {
            open_full_map(ui, pos, &ui.dim.clone());
            return;
        }
        Action::ToggleGrid => ui.chunk_grid = !ui.chunk_grid,
        Action::ResetDefaults => {
            ui.reset_settings();
            set_toast(ui, now, "已恢复默认设置");
        }
        Action::Page(p) => {
            let p = p.min(PAGE_NAMES.len() - 1);
            if p != ui.menu_page {
                ui.menu_page = p;
                ui.page_anim = 0.0;
            }
        }
        Action::MapCenter => {
            ui.map_cx = pos[0];
            ui.map_cz = pos[2];
        }
        Action::MapZoomIn => {
            if ui.map_zoom > 0 {
                ui.map_zoom -= 1;
            }
        }
        Action::MapZoomOut => {
            if ui.map_zoom + 1 < MAP_STEPS.len() {
                ui.map_zoom += 1;
            }
        }
        Action::MapAddWp => {
            let dim = if ui.dim.is_empty() {
                "minecraft:overworld".to_owned()
            } else {
                ui.dim.clone()
            };
            let x = ui.map_cx;
            let z = ui.map_cz;
            let y = player_height_at(ui, pos);
            begin_add_prompt(host, ui, x, y, z, dim, now);
            return;
        }
        Action::MapOpenWpList => {
            open_wp_menu(ui);
            return;
        }
    }
    save_state(host, ui);
}

// ---------------------------------------------------------------------------
// Input
// ---------------------------------------------------------------------------

fn press_menu(host: &mut dyn ClientHost, ui: &mut Ui, point: [f32; 2], now: u64, pos: [f64; 3]) {
    if !ui.menu {
        return;
    }
    if hit(ui.close_rect, point, 0.0) {
        ui.menu = false;
        return;
    }
    for (i, r) in ui.tabs.iter().enumerate() {
        if hit(*r, point, 0.0) {
            perform_action(host, ui, Action::Page(i), now, pos);
            return;
        }
    }
    for i in 0..ui.row_count {
        if hit(ui.rows[i], point, 0.0) {
            if let Some(a) = ui.actions.get(i).copied() {
                perform_action(host, ui, a, now, pos);
            }
            return;
        }
    }
    if !hit(ui.panel, point, 0.0) {
        ui.menu = false;
    }
}

fn press_wp_menu(host: &mut dyn ClientHost, ui: &mut Ui, point: [f32; 2], now: u64, pos: [f64; 3]) {
    if !ui.wp_menu {
        return;
    }
    if hit(ui.wp_close, point, 0.0) {
        ui.wp_menu = false;
        return;
    }
    if hit(ui.wp_add_btn, point, 0.0) {
        let dim = if ui.dim.is_empty() {
            "minecraft:overworld".to_owned()
        } else {
            ui.dim.clone()
        };
        begin_add_prompt(host, ui, pos[0], pos[1], pos[2], dim, now);
        return;
    }
    let pages = ((ui.wps.len() + MAX_WP_ROWS - 1) / MAX_WP_ROWS).max(1);
    if hit(ui.wp_prev, point, 0.0) {
        if ui.wp_page > 0 {
            ui.wp_page -= 1;
        }
        return;
    }
    if hit(ui.wp_next, point, 0.0) {
        if ui.wp_page + 1 < pages {
            ui.wp_page += 1;
        }
        return;
    }
    for slot in 0..ui.wp_row_count {
        let idx = ui.wp_page * MAX_WP_ROWS + slot;
        if idx >= ui.wps.len() {
            break;
        }
        if hit(ui.wp_name_btn[slot], point, 0.0) {
            begin_rename_prompt(host, ui, idx, now);
            return;
        }
        if hit(ui.wp_tp_btn[slot], point, 0.0) {
            teleport_to_waypoint(host, ui, idx, now);
            return;
        }
        if hit(ui.wp_del[slot], point, 0.0) {
            ui.wps.remove(idx);
            let new_pages = ((ui.wps.len() + MAX_WP_ROWS - 1) / MAX_WP_ROWS).max(1);
            ui.wp_page = ui.wp_page.min(new_pages - 1);
            set_toast(ui, now, "已删除路径点");
            save_state(host, ui);
            return;
        }
        if hit(ui.wp_vis_btn[slot], point, 0.0) {
            if let Some(w) = ui.wps.get_mut(idx) {
                w.visible = !w.visible;
            }
            save_state(host, ui);
            return;
        }
        if hit(ui.wp_color[slot], point, 0.0) {
            if let Some(w) = ui.wps.get_mut(idx) {
                w.color = (w.color + 1) % WAYPOINT_COLORS.len();
            }
            save_state(host, ui);
            return;
        }
    }
    if !hit(ui.wp_panel, point, 0.0) {
        ui.wp_menu = false;
    }
}

fn press_map(host: &mut dyn ClientHost, ui: &mut Ui, point: [f32; 2], now: u64, pos: [f64; 3]) {
    if !ui.map_open {
        return;
    }
    if hit(ui.map_close, point, 0.0) {
        ui.map_open = false;
        ui.map_drag = false;
        return;
    }
    if hit(ui.map_center_btn, point, 0.0) {
        perform_action(host, ui, Action::MapCenter, now, pos);
        return;
    }
    if hit(ui.map_zoom_in, point, 0.0) {
        perform_action(host, ui, Action::MapZoomIn, now, pos);
        return;
    }
    if hit(ui.map_zoom_out, point, 0.0) {
        perform_action(host, ui, Action::MapZoomOut, now, pos);
        return;
    }
    if hit(ui.map_add_btn, point, 0.0) {
        perform_action(host, ui, Action::MapAddWp, now, pos);
        return;
    }
    if hit(ui.map_wp_btn, point, 0.0) {
        perform_action(host, ui, Action::MapOpenWpList, now, pos);
        return;
    }
    if hit(ui.map_rect, point, 0.0) {
        ui.map_drag = true;
        ui.map_drag_moved = false;
        ui.map_drag_start = point;
        ui.map_drag_cx = ui.map_cx;
        ui.map_drag_cz = ui.map_cz;
    }
}

fn release_map(ui: &mut Ui, point: [f32; 2]) {
    if !ui.map_drag {
        return;
    }
    ui.map_drag = false;
    if !ui.map_drag_moved && hit(ui.map_rect, point, 0.0) {
        // A plain tap on the world map does nothing (waypoints go through the button).
    }
}

fn touch_phase0(
    host: &mut dyn ClientHost,
    event: &mut TouchInputEvent,
    now: u64,
) -> Flow {
    let hs = *lock(&HUD_SIZE);
    if hs[0] <= 0.0 || hs[1] <= 0.0 {
        return Flow::Continue;
    }
    let point = [event.point[0] * hs[0], event.point[1] * hs[1]];
    let Some((pos, _, _)) = player_view(host) else {
        return Flow::Continue;
    };
    let mut handled = false;
    let mut zoom_changed = false;
    with_ui(|ui| {
        if ui.map_open {
            press_map(host, ui, point, now, pos);
            handled = true;
        } else if ui.wp_menu {
            press_wp_menu(host, ui, point, now, pos);
            handled = true;
        } else if ui.menu {
            press_menu(host, ui, point, now, pos);
            handled = true;
        } else if ui.enabled && !ui.hidden && hit(ui.hud_zoom_in, point, 1.5) {
            adjust_zoom(ui, -1.0);
            zoom_changed = true;
            handled = true;
        } else if ui.enabled && !ui.hidden && hit(ui.hud_zoom_out, point, 1.5) {
            adjust_zoom(ui, 1.0);
            zoom_changed = true;
            handled = true;
        } else if hit(ui.hud_map_rect, point, 2.0) && ui.enabled && !ui.hidden {
            ui.touch_id = Some(event.id);
            ui.touch_start = point;
            ui.touch_moved = false;
            handled = true;
        }
    });
    if zoom_changed {
        with_ui(|ui| save_state(host, ui));
    }
    if handled {
        event.cancelled = true;
        Flow::Cancel
    } else {
        Flow::Continue
    }
}

fn touch_input(
    host: &mut dyn ClientHost,
    event: &mut TouchInputEvent,
    now: u64,
) -> Flow {
    if !host.playing() || screen_up(host) {
        return Flow::Continue;
    }
    if event.cancelled && event.phase != 0 {
        // Another consumer already owns this finger: drop gesture bookkeeping.
        with_ui(|ui| {
            if ui.touch_id == Some(event.id) {
                ui.touch_id = None;
            }
            if ui.map_drag {
                ui.map_drag = false;
            }
        });
        return Flow::Continue;
    }
    let hs = *lock(&HUD_SIZE);
    if hs[0] <= 0.0 || hs[1] <= 0.0 {
        return Flow::Continue;
    }
    let point = [event.point[0] * hs[0], event.point[1] * hs[1]];
    if player_view(host).is_none() {
        return Flow::Continue;
    }
    match event.phase {
        0 => {
            let other_finger = with_ui(|ui| {
                ui.touch_id.is_some_and(|id| id != event.id) && !ui.menu && !ui.wp_menu && !ui.map_open
            });
            if other_finger {
                event.cancelled = true;
                Flow::Cancel
            } else {
                touch_phase0(host, event, now)
            }
        }
        1 => {
            let mut handled = false;
            with_ui(|ui| {
                if ui.map_open {
                    if ui.map_drag {
                        let dx = point[0] - ui.map_drag_start[0];
                        let dy = point[1] - ui.map_drag_start[1];
                        if dx.abs() + dy.abs() > 5.0 {
                            ui.map_drag_moved = true;
                        }
                        let step = MAP_STEPS[ui.map_zoom.min(MAP_STEPS.len() - 1)] as f64;
                        let bpp = step / f64::from(ui.map_cell.max(1.0));
                        ui.map_cx = ui.map_drag_cx - f64::from(dx) * bpp;
                        ui.map_cz = ui.map_drag_cz - f64::from(dy) * bpp;
                        ui.map_drag_start = point;
                        ui.map_drag_cx = ui.map_cx;
                        ui.map_drag_cz = ui.map_cz;
                    }
                    handled = true;
                } else if ui.wp_menu || ui.menu {
                    handled = true;
                } else if ui.touch_id == Some(event.id) {
                    let dx = point[0] - ui.touch_start[0];
                    let dy = point[1] - ui.touch_start[1];
                    if dx * dx + dy * dy > 64.0 {
                        ui.touch_moved = true;
                    }
                    handled = true;
                }
            });
            if handled {
                event.cancelled = true;
                Flow::Cancel
            } else {
                Flow::Continue
            }
        }
        2 | 3 => {
            let mut handled = false;
            with_ui(|ui| {
                if ui.map_open {
                    if ui.map_drag {
                        release_map(ui, point);
                    }
                    handled = true;
                } else if ui.wp_menu || ui.menu {
                    handled = true;
                } else if ui.touch_id == Some(event.id) {
                    let tap = event.phase == 2 && !ui.touch_moved;
                    ui.touch_id = None;
                    if tap {
                        if ui.enabled && !ui.hidden {
                            ui.menu = true;
                            ui.wp_menu = false;
                            ui.map_open = false;
                        }
                        handled = true;
                    } else {
                        handled = true;
                    }
                }
            });
            if handled {
                event.cancelled = true;
                Flow::Cancel
            } else {
                Flow::Continue
            }
        }
        _ => Flow::Continue,
    }
}

// ---------------------------------------------------------------------------
// Mod hooks
// ---------------------------------------------------------------------------

#[derive(Default)]
struct XMinimap;

#[mod_api::horizon_mod]
impl Hooks for XMinimap {
    fn register(&self, r: &mut dyn Registrar, _cx: &RegistrationContext) {
        let _ = r.register_setting(SettingSpec::toggle(
            SETTINGS_KEY,
            "Xaero's 小地图设置记忆",
            true,
        ));
        let _ = r.register_key_mapping(KeyRegistration::new("options", "key.keyboard.y"));
        let _ = r.register_key_mapping(KeyRegistration::new("full_map", "key.keyboard.x"));
        let _ = r.register_key_mapping(KeyRegistration::new("waypoints", "key.keyboard.u"));
        let _ = r.register_key_mapping(KeyRegistration::new("zoom_in", "key.keyboard.equals"));
        let _ = r.register_key_mapping(KeyRegistration::new("zoom_out", "key.keyboard.minus"));
        let _ = r.register_key_mapping(KeyRegistration::new("toggle_minimap", "key.keyboard.m"));
    }

    fn client_tick_pre(&self, host: &mut dyn ClientHost, _event: &mut ClientTickPreEvent) {
        if !host.playing() {
            with_ui(|ui| {
                ui.loaded = false;
                ui.menu = false;
                ui.wp_menu = false;
                ui.map_open = false;
                ui.map_drag = false;
                ui.touch_id = None;
                ui.pending_add = None;
                ui.hud_zoom_in = [0.0; 4];
                ui.hud_zoom_out = [0.0; 4];
                ui.entities.clear();
            });
            return;
        }
        with_ui(|ui| {
            if !ui.loaded {
                load_state(host, ui);
                ui.loaded = true;
                ui.tick = 0;
                ui.entities.clear();
                ui.biome_id = None;
                ui.map.valid = false;
            }
        });
        let Some((pos, _, _)) = player_view(host) else {
            return;
        };
        // Poll registered key mappings.
        let mut open_options = false;
        let mut open_map = false;
        let mut open_wps = false;
        let mut zoom_in = false;
        let mut zoom_out = false;
        let mut toggle_hidden = false;
        while host.consume_click(MOD_ID, "toggle_minimap") {
            toggle_hidden = !toggle_hidden;
        }
        while host.consume_click(MOD_ID, "options") {
            open_options = !open_options;
        }
        while host.consume_click(MOD_ID, "full_map") {
            open_map = !open_map;
        }
        while host.consume_click(MOD_ID, "waypoints") {
            open_wps = !open_wps;
        }
        while host.consume_click(MOD_ID, "zoom_in") {
            zoom_in = !zoom_in;
        }
        while host.consume_click(MOD_ID, "zoom_out") {
            zoom_out = !zoom_out;
        }
        let screen = screen_up(host);
        let mut changed = false;
        with_ui(|ui| {
            if screen {
                return;
            }
            if toggle_hidden {
                ui.hidden = !ui.hidden;
                if ui.hidden {
                    close_overlays(ui);
                }
                changed = true;
            }
            if open_options && !ui.hidden && ui.enabled {
                toggle_menu(ui, None);
            }
            if open_wps && !ui.hidden && ui.enabled {
                if ui.wp_menu {
                    ui.wp_menu = false;
                } else {
                    open_wp_menu(ui);
                }
            }
            if open_map && !ui.hidden && ui.enabled {
                if ui.map_open {
                    ui.map_open = false;
                    ui.map_drag = false;
                } else {
                    open_full_map(ui, pos, &ui.dim.clone());
                }
            }
            if zoom_in && ui.current_zoom() > ZOOM_MIN + 0.001 {
                adjust_zoom(ui, -1.0);
                changed = true;
            }
            if zoom_out && ui.current_zoom() < ZOOM_MAX - 0.001 {
                adjust_zoom(ui, 1.0);
                changed = true;
            }
        });
        if changed {
            with_ui(|ui| save_state(host, ui));
        }
    }

    fn client_tick_post(&self, host: &mut dyn ClientHost, _event: &mut ClientTickPostEvent) {
        let now = host.millis();
        if !host.playing() {
            return;
        }
        let Some((pos, _yaw, alive)) = player_view(host) else {
            return;
        };
        let dim = host
            .camera()
            .map(|c| c.dimension)
            .unwrap_or_else(|| "minecraft:overworld".to_owned());
        let mut save_needed = false;
        let mut need_entities = false;
        let mut need_biome = false;
        let mut query = (pos, 0.0f64, dim.clone());
        with_ui(|ui| {
            if ui.dim != dim {
                ui.dim = dim.clone();
                ui.biome_id = None;
                ui.map.valid = false;
                ui.entities.clear();
            }
            let had_alive = ui.was_alive;
            ui.was_alive = alive;
            if handled_death(ui, alive, had_alive, pos, &dim) {
                save_needed = true;
            }
            ui.last_pos = pos;
            ui.tick = ui.tick.wrapping_add(1);
            let reach = ui.current_size() * 0.5 * ui.current_zoom() * 1.5 + 16.0;
            query = (pos, f64::from(reach.max(48.0)), dim.clone());
            need_entities = ui.radar && ui.tick % 4 == 0;
            need_biome = ui.biome && ui.tick % 20 == 0;
        });
        if need_entities {
            if let Some(level) = host.level(&query.2) {
                let list = host.client_entities_in_range(level, query.0, query.1, 256);
                with_ui(|ui| ui.entities = list);
            }
        }
        if need_biome {
            if let Some(level) = host.level(&query.2) {
                let p = [
                    query.0[0].floor() as i32,
                    query.0[1].floor() as i32,
                    query.0[2].floor() as i32,
                ];
                let b = level.client_biome(host, p);
                with_ui(|ui| ui.biome_id = b);
            }
        }
        if save_needed {
            with_ui(|ui| save_state(host, ui));
        }
        let _ = now;
    }

    fn screen_render_post(&self, host: &dyn ClientHost, _event: &mut ScreenRenderPostEvent<'_>) {
        SCREEN_SEEN.store(host.millis(), std::sync::atomic::Ordering::Relaxed);
    }

    fn gui_render_post(&self, host: &dyn ClientHost, event: &mut GuiRenderPostEvent<'_>) {
        draw(host, event);
    }

    fn touch_input(&self, host: &mut dyn ClientHost, event: &mut TouchInputEvent) -> Flow {
        let now = host.millis();
        touch_input(host, event, now)
    }

    fn mouse_button_pre(
        &self,
        host: &mut dyn ClientHost,
        event: &mut MouseButtonPreEvent,
    ) -> Flow {
        if event.button != 0 || !host.playing() || screen_up(host) {
            return Flow::Continue;
        }
        let now = host.millis();
        let cursor = host.cursor();
        let Some((pos, _, _)) = player_view(host) else {
            return Flow::Continue;
        };
        let mut handled = false;
        let mut zoom_changed = false;
        with_ui(|ui| {
            if ui.map_open {
                if event.pressed {
                    press_map(host, ui, cursor, now, pos);
                } else {
                    release_map(ui, cursor);
                }
                handled = true;
            } else if ui.wp_menu {
                if event.pressed {
                    press_wp_menu(host, ui, cursor, now, pos);
                }
                handled = true;
            } else if ui.menu {
                if event.pressed {
                    press_menu(host, ui, cursor, now, pos);
                }
                handled = true;
            } else if event.pressed && ui.enabled && !ui.hidden && hit(ui.hud_zoom_in, cursor, 1.5) {
                adjust_zoom(ui, -1.0);
                zoom_changed = true;
                handled = true;
            } else if event.pressed && ui.enabled && !ui.hidden && hit(ui.hud_zoom_out, cursor, 1.5) {
                adjust_zoom(ui, 1.0);
                zoom_changed = true;
                handled = true;
            } else if event.pressed && ui.enabled && !ui.hidden && hit(ui.hud_map_rect, cursor, 2.0) {
                ui.menu = true;
                ui.wp_menu = false;
                ui.map_open = false;
                handled = true;
            }
        });
        if zoom_changed {
            with_ui(|ui| save_state(host, ui));
        }
        if handled {
            Flow::Cancel
        } else {
            Flow::Continue
        }
    }

    fn client_chat(&self, host: &mut dyn ClientHost, event: &mut ClientChatEvent<'_>) -> Flow {
        let msg = event.message.trim().to_owned();
        let now = host.millis();
        if let Some(rest) = msg.strip_prefix("xminimap_add") {
            let raw = sanitize_name(rest);
            let fallback_pos = player_view(host).map(|(p, _, _)| p).unwrap_or([0.0; 3]);
            let fallback_dim = host
                .camera()
                .map(|c| c.dimension)
                .unwrap_or_else(|| "minecraft:overworld".to_owned());
            with_ui(|ui| {
                let (p, d) = ui.pending_add.take().unwrap_or((fallback_pos, fallback_dim));
                let name = if raw.is_empty() {
                    next_name(&ui.wps, "路径点")
                } else {
                    raw
                };
                add_waypoint_at(ui, name, p[0], p[1], p[2], d, false);
                set_toast(ui, now, "已添加路径点");
                save_state(host, ui);
            });
            event.cancelled = true;
            let _ = host.close_screen();
            return Flow::Cancel;
        }
        if let Some(rest) = msg.strip_prefix("xminimap_rename") {
            let rest = rest.trim_start();
            if let Some((idx_s, raw)) = rest.split_once(' ') {
                if let Ok(idx) = idx_s.parse::<usize>() {
                    let name = sanitize_name(raw);
                    if !name.is_empty() {
                        with_ui(|ui| {
                            if let Some(w) = ui.wps.get_mut(idx) {
                                w.name = name;
                                set_toast(ui, now, "已重命名路径点");
                                save_state(host, ui);
                            }
                        });
                    }
                }
            }
            event.cancelled = true;
            let _ = host.close_screen();
            return Flow::Cancel;
        }
        Flow::Continue
    }

    fn key_mapping_pre(
        &self,
        _host: &mut dyn ClientHost,
        _event: &mut KeyMappingPreEvent<'_>,
    ) -> Flow {
        Flow::Continue
    }

    fn minimap(&self, _host: &dyn ClientHost, _event: &mut MinimapEvent) -> Option<Minimap> {
        with_ui(|ui| {
            if !ui.enabled || ui.hidden {
                return None;
            }
            Some(Minimap {
                corner: ui.current_corner(),
                size: ui.current_size(),
                blocks_per_pixel: ui.current_zoom(),
                rotate: ui.rotate,
                round: ui.round,
            })
        })
    }
}

fn handled_death(ui: &mut Ui, alive: bool, had_alive: bool, pos: [f64; 3], dim: &str) -> bool {
    if alive {
        ui.death_guard = false;
        return false;
    }
    if had_alive && !ui.death_guard && ui.death_wps {
        let name = next_name(&ui.wps, "死亡点");
        add_waypoint_at(
            ui,
            name,
            ui.last_pos[0],
            ui.last_pos[1],
            ui.last_pos[2],
            if ui.dim.is_empty() {
                dim.to_owned()
            } else {
                ui.dim.clone()
            },
            true,
        );
        ui.death_guard = true;
        let _ = pos;
        return true;
    }
    false
}
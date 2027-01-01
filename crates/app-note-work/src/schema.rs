use std::collections::BTreeMap;
use std::collections::hash_map::DefaultHasher;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::time::{SystemTime, UNIX_EPOCH};

use app_core::{Point2D, Rect2D, StrokePoint};
use serde::de::{self, Deserializer, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};

/// Globally unique, CRDT-safe, JS-safe entity identifier (format `"{peer_hex}:{seq}"`,
/// while also transparently accepting legacy v1 numeric IDs like `"1"` on load).
pub type EntityId = String;

pub const NOTE_SCHEMA_VERSION: u32 = 2;
pub const WORK_SCHEMA_VERSION: u32 = 2;
pub const WORK_BOARD_PAGE_ID: &str = "0";
pub const DEFAULT_PAGE_WIDTH: f32 = 595.0;
pub const DEFAULT_PAGE_HEIGHT: f32 = 842.0;

pub fn peer_tag_from_peer_id(peer_id: u64) -> String {
    format!("{peer_id:x}")
}

pub fn fresh_peer_tag() -> String {
    peer_tag_from_peer_id(loro::LoroDoc::new().peer_id())
}

/// Backward-compatible deserializer accepting either v2 string IDs (`"a3f9:1"`)
/// or legacy v1 numeric IDs (`1`, `42` -> `"1"`, `"42"`).
pub fn de_entity_id<'de, D>(deserializer: D) -> Result<EntityId, D::Error>
where
    D: Deserializer<'de>,
{
    struct EntityIdVisitor;

    impl<'de> Visitor<'de> for EntityIdVisitor {
        type Value = EntityId;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a string or integer entity ID")
        }

        fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
            Ok(v.to_string())
        }

        fn visit_string<E: de::Error>(self, v: String) -> Result<Self::Value, E> {
            Ok(v)
        }

        fn visit_u64<E: de::Error>(self, v: u64) -> Result<Self::Value, E> {
            Ok(v.to_string())
        }

        fn visit_i64<E: de::Error>(self, v: i64) -> Result<Self::Value, E> {
            Ok(v.to_string())
        }
    }

    deserializer.deserialize_any(EntityIdVisitor)
}

/// Backward-compatible deserializer for `Vec<EntityId>` (accepts both `["a:1"]` and legacy `[1, 2]`).
pub fn de_entity_id_vec<'de, D>(deserializer: D) -> Result<Vec<EntityId>, D::Error>
where
    D: Deserializer<'de>,
{
    struct VecVisitor;

    impl<'de> Visitor<'de> for VecVisitor {
        type Value = Vec<EntityId>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a sequence of string or integer entity IDs")
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            #[derive(Deserialize)]
            struct Helper(#[serde(deserialize_with = "de_entity_id")] EntityId);

            let mut out = Vec::with_capacity(seq.size_hint().unwrap_or(0));
            while let Some(Helper(id)) = seq.next_element()? {
                out.push(id);
            }
            Ok(out)
        }
    }

    deserializer.deserialize_seq(VecVisitor)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PenKind {
    #[default]
    Ballpoint,
    Fountain,
    Highlighter,
}

impl PenKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ballpoint => "ballpoint",
            Self::Fountain => "fountain",
            Self::Highlighter => "highlighter",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Self {
        match raw {
            "fountain" => Self::Fountain,
            "highlighter" => Self::Highlighter,
            _ => Self::Ballpoint,
        }
    }
}

/// Vector ink stroke stored in page-local coordinates (`.note`) or board coordinates (`.work`).
/// Uses a globally unique CRDT-safe `EntityId` (`"{peer_hex}:{seq}"`) mapped directly onto `loro`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InkStroke {
    #[serde(deserialize_with = "de_entity_id")]
    pub id: EntityId,
    #[serde(deserialize_with = "de_entity_id")]
    pub page_id: EntityId,
    pub pen: PenKind,
    pub color: String,
    pub width: f32,
    pub opacity: f32,
    pub z_index: i32,
    pub points: Vec<StrokePoint>,
    pub bbox: Rect2D,
}

impl Default for InkStroke {
    fn default() -> Self {
        Self {
            id: String::new(),
            page_id: WORK_BOARD_PAGE_ID.to_string(),
            pen: PenKind::Ballpoint,
            color: "#ffffff".to_string(),
            width: 2.5,
            opacity: 1.0,
            z_index: 0,
            points: Vec::new(),
            bbox: Rect2D {
                x: 0.0,
                y: 0.0,
                width: 0.0,
                height: 0.0,
            },
        }
    }
}

impl InkStroke {
    pub fn new(
        id: impl Into<EntityId>,
        page_id: impl Into<EntityId>,
        pen: PenKind,
        color: impl Into<String>,
        width: f32,
        z_index: i32,
        start: StrokePoint,
    ) -> Self {
        let opacity = if pen == PenKind::Highlighter { 0.35 } else { 1.0 };
        let mut stroke = Self {
            id: id.into(),
            page_id: page_id.into(),
            pen,
            color: color.into(),
            width: width.max(0.5),
            opacity,
            z_index,
            points: vec![start],
            bbox: Rect2D {
                x: start.x,
                y: start.y,
                width: 0.0,
                height: 0.0,
            },
        };
        stroke.recompute_bbox();
        stroke
    }

    pub fn push_points(&mut self, pts: &[StrokePoint]) {
        if pts.is_empty() {
            return;
        }
        self.points.extend_from_slice(pts);
        self.recompute_bbox();
    }

    pub fn recompute_bbox(&mut self) {
        let Some(first) = self.points.first() else {
            self.bbox = Rect2D {
                x: 0.0,
                y: 0.0,
                width: 0.0,
                height: 0.0,
            };
            return;
        };
        let mut min_x = first.x;
        let mut min_y = first.y;
        let mut max_x = first.x;
        let mut max_y = first.y;
        for pt in &self.points[1..] {
            min_x = min_x.min(pt.x);
            min_y = min_y.min(pt.y);
            max_x = max_x.max(pt.x);
            max_y = max_y.max(pt.y);
        }
        // Fountain pen downstrokes can swell up to ~2.2x base width; pad bbox accordingly
        let half_pad = if self.pen == PenKind::Fountain {
            self.width * 1.15
        } else {
            self.width * 0.5
        };
        self.bbox = Rect2D {
            x: min_x - half_pad,
            y: min_y - half_pad,
            width: (max_x - min_x) + half_pad * 2.0,
            height: (max_y - min_y) + half_pad * 2.0,
        };
    }

    #[allow(clippy::too_many_arguments)]
    pub fn from_points(
        id: impl Into<EntityId>,
        page_id: impl Into<EntityId>,
        pen: PenKind,
        color: impl Into<String>,
        width: f32,
        opacity: f32,
        z_index: i32,
        points: Vec<StrokePoint>,
    ) -> Self {
        let mut stroke = Self {
            id: id.into(),
            page_id: page_id.into(),
            pen,
            color: color.into(),
            width: width.max(0.5),
            opacity,
            z_index,
            points,
            bbox: Rect2D {
                x: 0.0,
                y: 0.0,
                width: 0.0,
                height: 0.0,
            },
        };
        stroke.recompute_bbox();
        stroke
    }

    pub fn translate(&mut self, dx: f32, dy: f32) {
        for pt in &mut self.points {
            pt.x += dx;
            pt.y += dy;
        }
        self.bbox.x += dx;
        self.bbox.y += dy;
    }

    /// Exact narrow-phase circle-vs-polyline collision check for Stroke Eraser.
    pub fn intersects_circle(&self, center: Point2D, radius: f32) -> bool {
        if self.points.is_empty() {
            return false;
        }
        let half_w = if self.pen == PenKind::Fountain {
            self.width * 0.85
        } else {
            self.width * 0.5
        };
        let hit_r = radius + half_w;
        let hit_r_sq = hit_r * hit_r;

        if self.points.len() == 1 {
            let p = self.points[0];
            return dist_sq(center, Point2D { x: p.x, y: p.y }) <= hit_r_sq;
        }

        for pair in self.points.windows(2) {
            let a = Point2D {
                x: pair[0].x,
                y: pair[0].y,
            };
            let b = Point2D {
                x: pair[1].x,
                y: pair[1].y,
            };
            if point_to_segment_dist_sq(center, a, b) <= hit_r_sq {
                return true;
            }
        }
        false
    }

    /// Precision partial vector clipping: removes only the sub-segments of this stroke inside
    /// `(center, radius)` (interpolating exact boundary intersection points).
    /// Returns `None` if untouched, or `Some(pieces)` with 0..N surviving vector fragments.
    pub fn clip_by_circle(&self, center: Point2D, radius: f32) -> Option<Vec<Vec<StrokePoint>>> {
        let eff_r = (radius + self.width * 0.15).max(0.5);
        clip_polyline_by_circle(&self.points, center, eff_r)
    }

    /// Returns `true` if at least half of this stroke's points lie inside the lasso polygon.
    pub fn selected_by_lasso(&self, polygon: &[Point2D]) -> bool {
        if self.points.is_empty() || polygon.len() < 3 {
            return false;
        }
        let inside_count = self
            .points
            .iter()
            .filter(|pt| point_in_polygon(Point2D { x: pt.x, y: pt.y }, polygon))
            .count();
        inside_count * 2 >= self.points.len()
    }

    /// Zero-allocation content fingerprint used for incremental CRDT diffing.
    pub fn content_fingerprint(&self) -> u64 {
        let mut h = DefaultHasher::new();
        self.id.hash(&mut h);
        self.page_id.hash(&mut h);
        self.pen.hash(&mut h);
        self.color.hash(&mut h);
        self.width.to_bits().hash(&mut h);
        self.opacity.to_bits().hash(&mut h);
        self.z_index.hash(&mut h);
        self.bbox.x.to_bits().hash(&mut h);
        self.bbox.y.to_bits().hash(&mut h);
        self.bbox.width.to_bits().hash(&mut h);
        self.bbox.height.to_bits().hash(&mut h);
        self.points.len().hash(&mut h);
        for pt in &self.points {
            pt.x.to_bits().hash(&mut h);
            pt.y.to_bits().hash(&mut h);
            pt.pressure.to_bits().hash(&mut h);
            pt.tilt_x.to_bits().hash(&mut h);
            pt.tilt_y.to_bits().hash(&mut h);
            pt.timestamp_ms.hash(&mut h);
        }
        h.finish()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PageBackground {
    Blank,
    Grid { spacing: f32 },
    Ruled { spacing: f32 },
    Dotted { spacing: f32 },
    PdfPage { pdf_page_index: u32 },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotePage {
    #[serde(deserialize_with = "de_entity_id")]
    pub id: EntityId,
    pub width: f32,
    pub height: f32,
    pub background: PageBackground,
}

impl Default for NotePage {
    fn default() -> Self {
        Self {
            id: "1".to_string(),
            width: DEFAULT_PAGE_WIDTH,
            height: DEFAULT_PAGE_HEIGHT,
            background: PageBackground::Blank,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NoteTextItem {
    #[serde(deserialize_with = "de_entity_id")]
    pub id: EntityId,
    #[serde(deserialize_with = "de_entity_id")]
    pub page_id: EntityId,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub text: String,
    pub color: String,
    pub font_size: f32,
    pub font_family: String,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub z_index: i32,
}

impl Default for NoteTextItem {
    fn default() -> Self {
        Self {
            id: String::new(),
            page_id: "1".to_string(),
            x: 48.0,
            y: 48.0,
            width: 240.0,
            text: String::new(),
            color: "#000000".to_string(),
            font_size: 16.0,
            font_family: "sans".to_string(),
            bold: false,
            italic: false,
            underline: false,
            z_index: 1,
        }
    }
}

/// Portable `.note` document manifest (stored alongside `crdt.loro` and optional
/// embedded `document.pdf` inside the `.note` ZIP archive).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NoteDocument {
    pub schema_version: u32,
    pub title: String,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    pub has_embedded_pdf: bool,
    pub pdf_original_name: Option<String>,
    pub pages: Vec<NotePage>,
    /// Keyed by CRDT-safe `stroke.id` (`"{peer_hex}:{seq}"`).
    pub strokes: BTreeMap<EntityId, InkStroke>,
    /// Free-standing typed text items placed on `.note` pages (keyed by CRDT-safe id).
    #[serde(default)]
    pub texts: BTreeMap<EntityId, NoteTextItem>,
    pub peer_tag: String,
    pub next_id: u64,
}

impl Default for NoteDocument {
    fn default() -> Self {
        Self::new_blank("Untitled Note", PageBackground::Ruled { spacing: 28.0 })
    }
}

impl NoteDocument {
    pub fn new_blank(title: impl Into<String>, background: PageBackground) -> Self {
        let now = unix_now_ms();
        let peer_tag = fresh_peer_tag();
        let first_page_id = format!("{peer_tag}:1");
        Self {
            schema_version: NOTE_SCHEMA_VERSION,
            title: title.into(),
            created_at_ms: now,
            updated_at_ms: now,
            has_embedded_pdf: false,
            pdf_original_name: None,
            pages: vec![NotePage {
                id: first_page_id,
                width: DEFAULT_PAGE_WIDTH,
                height: DEFAULT_PAGE_HEIGHT,
                background,
            }],
            strokes: BTreeMap::new(),
            texts: BTreeMap::new(),
            peer_tag,
            next_id: 2,
        }
    }

    pub fn new_for_pdf(
        title: impl Into<String>,
        pdf_original_name: impl Into<String>,
        page_sizes: &[(f32, f32)],
    ) -> Self {
        let now = unix_now_ms();
        let peer_tag = fresh_peer_tag();
        let mut next_id = 1u64;
        let pages: Vec<NotePage> = page_sizes
            .iter()
            .enumerate()
            .map(|(idx, &(w, h))| {
                let id = format!("{peer_tag}:{next_id}");
                next_id += 1;
                NotePage {
                    id,
                    width: w.max(1.0),
                    height: h.max(1.0),
                    background: PageBackground::PdfPage {
                        pdf_page_index: idx as u32,
                    },
                }
            })
            .collect();

        Self {
            schema_version: NOTE_SCHEMA_VERSION,
            title: title.into(),
            created_at_ms: now,
            updated_at_ms: now,
            has_embedded_pdf: true,
            pdf_original_name: Some(pdf_original_name.into()),
            pages,
            strokes: BTreeMap::new(),
            texts: BTreeMap::new(),
            peer_tag,
            next_id,
        }
    }

    pub fn set_peer_tag(&mut self, tag: String) {
        if !tag.is_empty() {
            self.peer_tag = tag;
        }
    }

    pub fn alloc_id(&mut self) -> EntityId {
        if self.peer_tag.is_empty() {
            self.peer_tag = fresh_peer_tag();
        }
        let seq = self.next_id.max(1);
        self.next_id = seq + 1;
        format!("{}:{seq}", self.peer_tag)
    }

    pub fn add_page(&mut self, width: f32, height: f32, background: PageBackground) -> EntityId {
        let id = self.alloc_id();
        self.pages.push(NotePage {
            id: id.clone(),
            width: width.max(1.0),
            height: height.max(1.0),
            background,
        });
        self.touch();
        id
    }

    pub fn touch(&mut self) {
        self.updated_at_ms = unix_now_ms();
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ChecklistItem {
    #[serde(deserialize_with = "de_entity_id")]
    pub id: EntityId,
    pub text: String,
    pub checked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CalendarEvent {
    #[serde(deserialize_with = "de_entity_id")]
    pub id: EntityId,
    pub day: u8,
    pub label: String,
}

/// How a `.note` file is imported into a `.work` board (per spec: either path link or snapshot image).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum NoteImportMode {
    PathRef {
        path: String,
    },
    RenderedImage {
        asset_name: String,
        source_note_path: Option<String>,
        page_index: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WorkObjectKind {
    PostIt {
        title: String,
        body: String,
        color: String,
    },
    Checklist {
        title: String,
        items: Vec<ChecklistItem>,
    },
    Table {
        title: String,
        headers: Vec<String>,
        rows: Vec<Vec<String>>,
    },
    Calendar {
        title: String,
        year: i32,
        month: u8,
        events: Vec<CalendarEvent>,
    },
    Link {
        url: String,
        title: String,
        description: String,
    },
    Photo {
        asset_name: String,
        caption: String,
    },
    Folder {
        title: String,
        #[serde(default, deserialize_with = "de_entity_id_vec")]
        child_ids: Vec<EntityId>,
        collapsed: bool,
    },
    NoteImport {
        note_title: String,
        import: NoteImportMode,
    },
    TextBox {
        text: String,
        color: String,
        font_size: u16,
        font_family: String,
        bold: bool,
        italic: bool,
        underline: bool,
        bg_color: String,
    },
}

impl WorkObjectKind {
    pub fn kind_tag(&self) -> &'static str {
        match self {
            Self::PostIt { .. } => "post_it",
            Self::Checklist { .. } => "checklist",
            Self::Table { .. } => "table",
            Self::Calendar { .. } => "calendar",
            Self::Link { .. } => "link",
            Self::Photo { .. } => "photo",
            Self::Folder { .. } => "folder",
            Self::NoteImport { .. } => "note_import",
            Self::TextBox { .. } => "text_box",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkObject {
    #[serde(deserialize_with = "de_entity_id")]
    pub id: EntityId,
    pub rect: Rect2D,
    pub z_index: i32,
    pub locked: bool,
    pub visible: bool,
    pub kind: WorkObjectKind,
}

impl WorkObject {
    /// Zero-allocation content fingerprint used for incremental CRDT diffing.
    pub fn content_fingerprint(&self) -> u64 {
        let mut h = DefaultHasher::new();
        self.id.hash(&mut h);
        self.rect.x.to_bits().hash(&mut h);
        self.rect.y.to_bits().hash(&mut h);
        self.rect.width.to_bits().hash(&mut h);
        self.rect.height.to_bits().hash(&mut h);
        self.z_index.hash(&mut h);
        self.locked.hash(&mut h);
        self.visible.hash(&mut h);
        self.kind.hash(&mut h);
        h.finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WorkConnector {
    #[serde(deserialize_with = "de_entity_id")]
    pub id: EntityId,
    #[serde(deserialize_with = "de_entity_id")]
    pub from_object_id: EntityId,
    #[serde(deserialize_with = "de_entity_id")]
    pub to_object_id: EntityId,
    pub label: String,
    pub color: String,
}

impl WorkConnector {
    /// Zero-allocation content fingerprint used for incremental CRDT diffing.
    pub fn content_fingerprint(&self) -> u64 {
        let mut h = DefaultHasher::new();
        self.hash(&mut h);
        h.finish()
    }
}

/// Infinite grid sandbox document (`.work`).
/// Objects, connectors, and strokes are keyed by CRDT-safe `EntityId`s synchronized via `loro`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkDocument {
    pub schema_version: u32,
    pub title: String,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    pub grid_size: f32,
    pub snap_to_grid: bool,
    pub objects: BTreeMap<EntityId, WorkObject>,
    pub connectors: BTreeMap<EntityId, WorkConnector>,
    pub strokes: BTreeMap<EntityId, InkStroke>,
    pub peer_tag: String,
    pub next_id: u64,
}

impl Default for WorkDocument {
    fn default() -> Self {
        Self::new("Untitled Work")
    }
}

impl WorkDocument {
    pub fn new(title: impl Into<String>) -> Self {
        let now = unix_now_ms();
        Self {
            schema_version: WORK_SCHEMA_VERSION,
            title: title.into(),
            created_at_ms: now,
            updated_at_ms: now,
            grid_size: 24.0,
            snap_to_grid: true,
            objects: BTreeMap::new(),
            connectors: BTreeMap::new(),
            strokes: BTreeMap::new(),
            peer_tag: fresh_peer_tag(),
            next_id: 1,
        }
    }

    pub fn set_peer_tag(&mut self, tag: String) {
        if !tag.is_empty() {
            self.peer_tag = tag;
        }
    }

    pub fn alloc_id(&mut self) -> EntityId {
        if self.peer_tag.is_empty() {
            self.peer_tag = fresh_peer_tag();
        }
        let seq = self.next_id.max(1);
        self.next_id = seq + 1;
        format!("{}:{seq}", self.peer_tag)
    }

    pub fn add_object(&mut self, rect: Rect2D, kind: WorkObjectKind) -> EntityId {
        let id = self.alloc_id();
        let next_z = self
            .objects
            .values()
            .map(|o| o.z_index)
            .max()
            .unwrap_or(0)
            + 1;
        self.objects.insert(
            id.clone(),
            WorkObject {
                id: id.clone(),
                rect,
                z_index: next_z,
                locked: false,
                visible: true,
                kind,
            },
        );
        self.touch();
        id
    }

    pub fn connect_objects(
        &mut self,
        from_object_id: &str,
        to_object_id: &str,
        label: impl Into<String>,
    ) -> Option<EntityId> {
        if from_object_id == to_object_id
            || !self.objects.contains_key(from_object_id)
            || !self.objects.contains_key(to_object_id)
        {
            return None;
        }
        let id = self.alloc_id();
        self.connectors.insert(
            id.clone(),
            WorkConnector {
                id: id.clone(),
                from_object_id: from_object_id.to_string(),
                to_object_id: to_object_id.to_string(),
                label: label.into(),
                color: "#ffffff".to_string(),
            },
        );
        self.touch();
        Some(id)
    }

    pub fn connector_endpoints(&self, conn: &WorkConnector) -> Option<(Point2D, Point2D)> {
        let from = self.objects.get(&conn.from_object_id)?;
        let to = self.objects.get(&conn.to_object_id)?;
        Some((rect_center(from.rect), rect_center(to.rect)))
    }

    pub fn touch(&mut self) {
        self.updated_at_ms = unix_now_ms();
    }
}

pub fn rect_center(r: Rect2D) -> Point2D {
    Point2D {
        x: r.x + r.width * 0.5,
        y: r.y + r.height * 0.5,
    }
}

pub fn rect_contains_point(r: Rect2D, p: Point2D) -> bool {
    p.x >= r.x && p.x <= r.x + r.width && p.y >= r.y && p.y <= r.y + r.height
}

pub fn dist_sq(a: Point2D, b: Point2D) -> f32 {
    let dx = a.x - b.x;
    let dy = a.y - b.y;
    dx * dx + dy * dy
}

pub fn point_to_segment_dist_sq(p: Point2D, a: Point2D, b: Point2D) -> f32 {
    let vx = b.x - a.x;
    let vy = b.y - a.y;
    let len_sq = vx * vx + vy * vy;
    if len_sq <= f32::EPSILON {
        return dist_sq(p, a);
    }
    let t = (((p.x - a.x) * vx + (p.y - a.y) * vy) / len_sq).clamp(0.0, 1.0);
    let proj = Point2D {
        x: a.x + t * vx,
        y: a.y + t * vy,
    };
    dist_sq(p, proj)
}

/// Ray-casting point-in-polygon check used by Lasso (Circle-to-move / Circle-to-cut).
pub fn point_in_polygon(p: Point2D, polygon: &[Point2D]) -> bool {
    if polygon.len() < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = polygon.len() - 1;
    for i in 0..polygon.len() {
        let pi = polygon[i];
        let pj = polygon[j];
        let intersects = ((pi.y > p.y) != (pj.y > p.y))
            && (p.x < (pj.x - pi.x) * (p.y - pi.y) / (pj.y - pi.y) + pi.x);
        if intersects {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Computes per-segment widths (length = `points.len().saturating_sub(1)`) for an authentic
/// directional Fountain Pen:
/// - Upstrokes & horizontal strokes stay at `base_width` (`1.0x`)
/// - Downstrokes smoothly swell up to ~`2.15x` `base_width` based on downward travel direction
/// - Real stylus pressure (when varying away from mouse defaults) adds gentle organic shading
/// - Distance-weighted exponential smoothing keeps turns and curves silky smooth
pub fn fountain_segment_widths(points: &[StrokePoint], base_width: f32) -> Vec<f32> {
    if points.len() < 2 {
        return Vec::new();
    }
    let base = base_width.max(0.5);
    let mut widths = Vec::with_capacity(points.len() - 1);
    let mut prev_w = base;

    for pair in points.windows(2) {
        let dx = pair[1].x - pair[0].x;
        let dy = pair[1].y - pair[0].y;
        let dist = dx.hypot(dy);
        let down = if dist > 0.05 {
            (dy / dist).max(0.0)
        } else {
            0.0
        };
        let p = pair[1].pressure;
        let pressure_factor = if p > 0.0 && (p - 0.5).abs() > 0.04 && (p - 0.6).abs() > 0.04 {
            (0.7 + p * 0.6).clamp(0.75, 1.3)
        } else {
            1.0
        };
        let target = (base * (1.0 + 1.15 * down.powf(1.15)) * pressure_factor).max(0.5);
        let alpha = (1.0 - (-dist / 5.5).exp()).clamp(0.14, 0.58);
        let cur_w = prev_w + (target - prev_w) * alpha;
        widths.push(cur_w);
        prev_w = cur_w;
    }
    widths
}

/// Exact circle-vs-polyline clipper used by the Precision Partial Vector Eraser.
/// Returns `None` if `pts` does not enter `(center, radius)`.
/// Otherwise returns `Some(fragments)` where degenerate micro-slivers are discarded.
pub fn clip_polyline_by_circle(
    pts: &[StrokePoint],
    center: Point2D,
    radius: f32,
) -> Option<Vec<Vec<StrokePoint>>> {
    if pts.is_empty() {
        return None;
    }
    let r = radius.max(0.5);
    let r_sq = r * r;

    // Fast AABB rejection before per-segment quadratic math
    let mut min_x = pts[0].x;
    let mut max_x = pts[0].x;
    let mut min_y = pts[0].y;
    let mut max_y = pts[0].y;
    for p in &pts[1..] {
        min_x = min_x.min(p.x);
        max_x = max_x.max(p.x);
        min_y = min_y.min(p.y);
        max_y = max_y.max(p.y);
    }
    if center.x + r < min_x || center.x - r > max_x || center.y + r < min_y || center.y - r > max_y
    {
        return None;
    }

    if pts.len() == 1 {
        let p = pts[0];
        return if dist_sq(center, Point2D { x: p.x, y: p.y }) <= r_sq {
            Some(Vec::new())
        } else {
            None
        };
    }

    let mut changed = false;
    let mut fragments: Vec<Vec<StrokePoint>> = Vec::new();
    let mut current: Vec<StrokePoint> = Vec::new();

    for pair in pts.windows(2) {
        let a = pair[0];
        let b = pair[1];
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let fx = a.x - center.x;
        let fy = a.y - center.y;
        let qa = dx * dx + dy * dy;

        if qa <= 1e-8 {
            if fx * fx + fy * fy <= r_sq {
                changed = true;
                flush_fragment(&mut fragments, &mut current);
            } else {
                push_dedup(&mut current, a);
                push_dedup(&mut current, b);
            }
            continue;
        }

        let qb = 2.0 * (fx * dx + fy * dy);
        let qc = (fx * fx + fy * fy) - r_sq;
        let disc = qb * qb - 4.0 * qa * qc;

        if disc <= 0.0 {
            push_dedup(&mut current, a);
            push_dedup(&mut current, b);
            continue;
        }

        let sqrt_disc = disc.sqrt();
        let inv_2a = 0.5 / qa;
        let t0 = (-qb - sqrt_disc) * inv_2a;
        let t1 = (-qb + sqrt_disc) * inv_2a;
        let u0 = t0.max(0.0);
        let u1 = t1.min(1.0);

        if u1 <= 0.0 || u0 >= 1.0 || (u1 - u0) <= 1e-5 {
            push_dedup(&mut current, a);
            push_dedup(&mut current, b);
            continue;
        }

        changed = true;

        if u0 > 1e-4 {
            push_dedup(&mut current, a);
            push_dedup(&mut current, lerp_stroke_point(a, b, u0));
        }
        flush_fragment(&mut fragments, &mut current);

        if u1 < 1.0 - 1e-4 {
            push_dedup(&mut current, lerp_stroke_point(a, b, u1));
            push_dedup(&mut current, b);
        }
    }

    flush_fragment(&mut fragments, &mut current);

    if !changed {
        return None;
    }

    // Discard sub-pixel degenerate slivers so repeated erasing never fragments strokes into dust
    fragments.retain(|frag| polyline_arc_length(frag) >= 0.75);
    Some(fragments)
}

fn lerp_stroke_point(a: StrokePoint, b: StrokePoint, t: f32) -> StrokePoint {
    let dt = (b.timestamp_ms as f64) - (a.timestamp_ms as f64);
    let ts = ((a.timestamp_ms as f64) + dt * f64::from(t)).max(0.0).round() as u64;
    StrokePoint {
        x: a.x + (b.x - a.x) * t,
        y: a.y + (b.y - a.y) * t,
        pressure: a.pressure + (b.pressure - a.pressure) * t,
        tilt_x: a.tilt_x + (b.tilt_x - a.tilt_x) * t,
        tilt_y: a.tilt_y + (b.tilt_y - a.tilt_y) * t,
        timestamp_ms: ts,
    }
}

fn push_dedup(buf: &mut Vec<StrokePoint>, pt: StrokePoint) {
    if let Some(last) = buf.last()
        && (last.x - pt.x).hypot(last.y - pt.y) < 0.05
    {
        return;
    }
    buf.push(pt);
}

fn flush_fragment(out: &mut Vec<Vec<StrokePoint>>, cur: &mut Vec<StrokePoint>) {
    if cur.len() >= 2 {
        out.push(std::mem::take(cur));
    } else {
        cur.clear();
    }
}

fn polyline_arc_length(pts: &[StrokePoint]) -> f32 {
    if pts.len() < 2 {
        return 0.0;
    }
    pts.windows(2)
        .map(|w| (w[1].x - w[0].x).hypot(w[1].y - w[0].y))
        .sum()
}

pub(crate) fn unix_now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

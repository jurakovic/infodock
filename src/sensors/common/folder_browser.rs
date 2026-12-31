//! The `folder-browser` popup, shared by Folder Menu and Start Menu: a header with
//! the current folder's title over a list of its folders and files. Each folder is listed on a
//! worker thread; rows show the shell's icon, or a built-in one where the shell has none, and
//! the name. A click (or Enter) opens a file and closes the popup, or goes into a folder (the
//! list slides); Back, ← or Backspace go up again. Alt reveals an item in Explorer; the header
//! opens the current folder itself. Typing jumps to a name, the wheel scrolls smoothly, and
//! grips on the free edges resize the popup.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::icon::{self, BuiltIn};
use super::icon_set::{BACK, FILE, FOLDER, GLOBE};
use super::popup_list::{self, ICON, INSET, ROW, SEPARATOR, TEXT_X, centered};
use crate::config::model::Edge;
use crate::i18n::t;
use crate::look::anim::{Easing, FRAME};
use crate::look::theme::{GRID, Theme};
use crate::platform::{
    AccessiblePopup, AccessibleRow, Bitmap, Canvas, Color, DirItem, Key, Listed, Platform, PointF,
    PointerButton, PopupCursor, PopupInput, RectF, SizeF, TextLayout, TextStyle, UiWaker,
    file_name,
};
use crate::sensors::popup::{Popup, PopupAlign, PopupCtx, PopupReply};
use crate::sensors::{Fetched, Props};

/// The header, a row like the others: it is clicked and highlighted as they are.
const HEADER: f32 = ROW;
/// The Back button at the header's right, a square.
const BACK_WIDTH: f32 = HEADER;
/// Where the list starts, below the header and the line.
const LIST_TOP: f32 = HEADER + SEPARATOR;
/// The narrowest list, with room for some twenty letters of a name at the default text size.
/// There is no widest, nor a tallest, but for the room beside the bar.
const MIN_WIDTH: f32 = 40.0 * GRID;
/// The lowest: four rows, one more than a turn of the wheel scrolls by default, so that none
/// passes unseen.
const MIN_HEIGHT: f32 = LIST_TOP + 4.0 * ROW;
/// A grip reaches this far into the content from its edge, and over the bubble's whole padding
/// outside it.
const GRIP: f32 = 4.0;
/// The first layout of a folder waits this long for its listing, so most folders appear
/// complete; a listing that takes longer than [`LOADING_AFTER`] says it is loading.
const FIRST_WAIT: Duration = Duration::from_millis(150);
const LOADING_AFTER: Duration = Duration::from_millis(200);
/// The list slides this long into a folder and back out.
const SLIDE: Duration = Duration::from_millis(250);
/// A wheel turn scrolls over this long.
const GLIDE: Duration = Duration::from_millis(100);
/// Typed characters within this long make one name to jump to.
const TYPE_AHEAD: Duration = Duration::from_secs(1);

/// A folder or file in the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// As [`DirItem::name`].
    pub name: String,
    pub path: String,
    pub folder: bool,
    /// More folders merged into this one (Start Menu); listed together with it.
    pub also: Vec<String>,
}

impl Item {
    /// The folders this item lists: its path and those merged into it.
    fn folders(&self) -> Vec<String> {
        std::iter::once(self.path.clone())
            .chain(self.also.iter().cloned())
            .collect()
    }
}

/// A row's icon when the shell has none: the folder, the globe for an internet shortcut
/// (`.url`), else the file.
fn built_in_icon(item: &Item) -> BuiltIn {
    if item.folder {
        FOLDER
    } else if item.path.to_ascii_lowercase().ends_with(".url") {
        GLOBE
    } else {
        FILE
    }
}

/// A folder's entries as Explorer lists them, the hidden ones if `show_hidden`: folders first,
/// then files, each in the order of `cmp`.
fn prepare(
    entries: Vec<DirItem>,
    show_hidden: bool,
    cmp: impl Fn(&str, &str) -> Ordering,
) -> Vec<Item> {
    let mut items: Vec<Item> = entries
        .into_iter()
        .filter(|e| match e.listed {
            Listed::Always => true,
            Listed::WithHidden => show_hidden,
            Listed::Never => false,
        })
        .map(|e| Item {
            name: e.name,
            path: e.path,
            folder: e.folder,
            also: Vec::new(),
        })
        .collect();
    sort(&mut items, cmp);
    items
}

/// Folders first, then files, each in the order of `cmp`.
fn sort(items: &mut [Item], cmp: impl Fn(&str, &str) -> Ordering) {
    items.sort_by(|a, b| b.folder.cmp(&a.folder).then_with(|| cmp(&a.name, &b.name)));
}

/// Several folders' lists as one: folders with the same name (ignoring case) become one folder
/// holding the union of their children, shown as in the earliest list, and of files with the same
/// name the earlier list's wins. The names on disk count, which may not be the ones shown. Sorted
/// as [`prepare`] sorts.
pub fn merge(lists: Vec<Vec<Item>>, cmp: impl Fn(&str, &str) -> Ordering) -> Vec<Item> {
    let mut items: Vec<Item> = Vec::new();
    let mut seen: HashMap<(bool, String), usize> = HashMap::new();
    for item in lists.into_iter().flatten() {
        match seen.entry((item.folder, file_name(&item.path).to_lowercase())) {
            Entry::Occupied(same) => {
                if item.folder {
                    let same = &mut items[*same.get()];
                    same.also.push(item.path);
                    same.also.extend(item.also);
                }
            }
            Entry::Vacant(slot) => {
                slot.insert(items.len());
                items.push(item);
            }
        }
    }
    sort(&mut items, cmp);
    items
}

/// Lists `folders` on a worker thread as one list, which wakes the bar thread when it is done.
/// Folders that cannot be read are left out, unless none can.
fn list(
    folders: Vec<String>,
    show_hidden: bool,
    platform: Arc<dyn Platform>,
    waker: UiWaker,
) -> Receiver<Result<Vec<Item>, String>> {
    let (tx, rx) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("folder".into())
        .spawn(move || {
            let cmp = |a: &str, b: &str| platform.compare_names(a, b);
            let mut lists = Vec::new();
            let mut error = None;
            for folder in &folders {
                match platform.list_dir(folder) {
                    Ok(entries) => lists.push(prepare(entries, show_hidden, cmp)),
                    Err(e) => {
                        tracing::info!("folder {folder:?} cannot be listed: {e}");
                        error.get_or_insert(e);
                    }
                }
            }
            let result = match (lists.len(), error) {
                (0, Some(e)) => Err(e),
                (1, _) => Ok(lists.pop().unwrap_or_default()),
                _ => Ok(merge(lists, cmp)),
            };
            if tx.send(result).is_ok() {
                waker.wake();
            }
        });
    if let Err(e) = spawned {
        // The sender went with the closure: the listing reads as failed.
        tracing::warn!("could not start listing a folder: {e}");
    }
    rx
}

/// How far an animation that started at `start` and lasts `length` is at `now`, 0–1.
fn progress(start: Instant, length: Duration, now: Instant) -> f32 {
    now.saturating_duration_since(start).as_secs_f32() / length.as_secs_f32()
}

enum Listing {
    Pending {
        rx: Receiver<Result<Vec<Item>, String>>,
        since: Instant,
    },
    Ready(Vec<Item>),
    Failed,
}

/// What the browser shows first and how big it is.
#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    /// The folder shown first; more folders merge into it (Start Menu).
    pub folders: Vec<String>,
    /// The header's text.
    pub title: String,
    pub show_hidden: bool,
    /// The popup's size, logical px.
    pub width: f32,
    pub height: f32,
}

/// Something the pointer or keyboard can act on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    Header,
    Back,
    Row(usize),
}

/// A resize grip: on the free vertical edge (width) or the edge away from the bar
/// (height).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Grip {
    Width,
    Height,
}

/// A grip being dragged: which, and how far from its edge it was taken, logical px.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Resize {
    grip: Grip,
    grab: f32,
}

/// A folder the browser shows, or showed before going into a subfolder.
struct Level {
    /// The folder, and any merged into it; the header opens the first.
    folders: Vec<String>,
    title: String,
    /// `None` until the first layout starts it.
    listing: Option<Listing>,
    /// How far the list is scrolled, logical px.
    scroll: f32,
    /// The hovered or selected target.
    current: Option<Target>,
    /// *Loading…* is shown.
    loading: bool,
}

impl Level {
    fn new(folders: Vec<String>, title: String) -> Self {
        Self {
            folders,
            title,
            listing: None,
            scroll: 0.0,
            current: None,
            loading: false,
        }
    }

    fn items(&self) -> &[Item] {
        match &self.listing {
            Some(Listing::Ready(items)) => items,
            _ => &[],
        }
    }

    /// Takes the listing's result if it is there, waiting at most `wait`; returns whether it
    /// arrived.
    fn receive(&mut self, wait: Duration) -> bool {
        let Some(Listing::Pending { rx, .. }) = &self.listing else {
            return false;
        };
        let result = if wait.is_zero() {
            rx.try_recv().map_err(|e| e == TryRecvError::Disconnected)
        } else {
            rx.recv_timeout(wait)
                .map_err(|e| e == mpsc::RecvTimeoutError::Disconnected)
        };
        self.listing = Some(match result {
            Ok(Ok(items)) => Listing::Ready(items),
            Ok(Err(_)) | Err(true) => Listing::Failed,
            Err(false) => return false,
        });
        self.loading = false;
        true
    }
}

/// A visible row: its index, icon (`None` while the shell icon loads) and name.
type RowView = (usize, Option<Bitmap>, TextLayout);

/// The list sliding away while the next one slides in.
struct Slide {
    start: Instant,
    /// Into a subfolder (the lists move left); back out moves them right.
    forward: bool,
    /// The list going away, as it was drawn.
    rows: Vec<RowView>,
    scroll: f32,
    message: Option<TextLayout>,
    /// How far it has moved, 0–1, eased.
    progress: f32,
}

/// The list scrolling smoothly to `to`.
struct Glide {
    from: f32,
    to: f32,
    start: Instant,
}

/// The laid-out content.
#[derive(Default)]
struct View {
    size: SizeF,
    header: Option<TextLayout>,
    /// The Back button's icon, after going into a subfolder.
    back: Option<Bitmap>,
    rows: Vec<RowView>,
    /// That the folder is empty or cannot be read, or *Loading…*.
    message: Option<TextLayout>,
    list_height: f32,
}

pub struct FolderBrowser {
    show_hidden: bool,
    /// The popup's size as set, logical px; shown smaller where the room is smaller.
    width: f32,
    height: f32,
    /// The first folder, then each subfolder gone into; the last one shows.
    levels: Vec<Level>,
    /// Where the left button went down.
    pressed: Option<Target>,
    /// The grip under the pointer, and the one being dragged.
    hover_grip: Option<Grip>,
    resize: Option<Resize>,
    /// The size was dragged: it is to be saved.
    resized: bool,
    slide: Option<Slide>,
    glide: Option<Glide>,
    /// Typed so far, and when the last character came.
    typed: String,
    typed_at: Option<Instant>,
    /// The next animation frame.
    frame_at: Option<Instant>,
    view: View,
}

impl FolderBrowser {
    pub fn new(options: Options) -> Self {
        Self {
            show_hidden: options.show_hidden,
            width: options.width,
            height: options.height,
            levels: vec![Level::new(options.folders, options.title)],
            pressed: None,
            hover_grip: None,
            resize: None,
            resized: false,
            slide: None,
            glide: None,
            typed: String::new(),
            typed_at: None,
            frame_at: None,
            view: View::default(),
        }
    }

    /// Lays the popup out with the current folder's items, for tests that need them: a busy
    /// computer may list the folder later than the first layout waits.
    #[cfg(test)]
    pub fn layout_listed(&mut self, cx: &PopupCtx) -> SizeF {
        let mut size = self.layout(cx);
        if self.level_mut().receive(Duration::from_secs(10)) {
            size = self.layout(cx);
        }
        assert!(
            matches!(self.level().listing, Some(Listing::Ready(_))),
            "the folder is not listed"
        );
        size
    }

    fn level(&self) -> &Level {
        // Never empty: `back` keeps the first level.
        &self.levels[self.levels.len() - 1]
    }

    fn level_mut(&mut self) -> &mut Level {
        let last = self.levels.len() - 1;
        &mut self.levels[last]
    }

    fn items(&self) -> &[Item] {
        self.level().items()
    }

    /// The most the list may scroll.
    fn max_scroll(&self) -> f32 {
        (self.items().len() as f32 * ROW - self.view.list_height).max(0.0)
    }

    fn clamp_scroll(&mut self) {
        let max = self.max_scroll();
        let level = self.level_mut();
        level.scroll = level.scroll.clamp(0.0, max);
    }

    /// The target at `at` (content px).
    fn target_at(&self, at: PointF) -> Option<Target> {
        let width = self.view.size.width;
        if at.x < 0.0 || at.x >= width || at.y < 0.0 {
            return None;
        }
        if at.y < HEADER {
            let back = self.levels.len() > 1 && at.x >= width - BACK_WIDTH;
            return Some(if back { Target::Back } else { Target::Header });
        }
        let y = at.y - LIST_TOP;
        if y < 0.0 || y >= self.view.list_height {
            return None;
        }
        let index = ((y + self.level().scroll) / ROW).floor() as usize;
        (index < self.items().len()).then_some(Target::Row(index))
    }

    /// The grip at `at` (content px): the free vertical edge, or the edge away from the bar.
    fn grip_at(&self, at: PointF, cx: &PopupCtx) -> Option<Grip> {
        let SizeF { width, height } = self.view.size;
        let pad = cx.theme.popup_pad;
        let across = |v: f32, length: f32| (-pad..=length + pad).contains(&v);
        let at_start = |v: f32| (-pad..=GRIP).contains(&v);
        let at_end = |v: f32, length: f32| (length - GRIP..=length + pad).contains(&v);
        let on_width = if cx.free_left {
            at_start(at.x)
        } else {
            at_end(at.x, width)
        };
        let on_height = match cx.edge {
            Edge::Bottom => at_start(at.y),
            Edge::Top => at_end(at.y, height),
        };
        if on_width && across(at.y, height) {
            Some(Grip::Width)
        } else if on_height && across(at.x, width) {
            Some(Grip::Height)
        } else {
            None
        }
    }

    /// Drags the grip to `at` (content px): the free edge follows the pointer.
    fn drag(&mut self, resize: Resize, at: PointF, cx: &PopupCtx) -> PopupReply {
        let SizeF { width, height } = self.view.size;
        let size = match resize.grip {
            Grip::Width if cx.free_left => width - (at.x - resize.grab),
            Grip::Width => at.x - resize.grab,
            Grip::Height if cx.edge == Edge::Bottom => height - (at.y - resize.grab),
            Grip::Height => at.y - resize.grab,
        };
        let (current, least, room) = match resize.grip {
            Grip::Width => (&mut self.width, MIN_WIDTH, cx.room.width),
            Grip::Height => (&mut self.height, MIN_HEIGHT, cx.room.height),
        };
        let size = size.min(room).max(least).round();
        if size == *current {
            return PopupReply::Nothing;
        }
        *current = size;
        PopupReply::Relayout
    }

    /// Where the pointer took `grip` at `at`, from its edge.
    fn grab(&self, grip: Grip, at: PointF, cx: &PopupCtx) -> f32 {
        let SizeF { width, height } = self.view.size;
        match grip {
            Grip::Width if cx.free_left => at.x,
            Grip::Width => at.x - width,
            Grip::Height if cx.edge == Edge::Bottom => at.y,
            Grip::Height => at.y - height,
        }
    }

    /// Scrolls so row `index` is in view.
    fn reveal_row(&mut self, index: usize) {
        self.glide = None;
        let list_height = self.view.list_height;
        let level = self.level_mut();
        let top = index as f32 * ROW;
        if top < level.scroll {
            level.scroll = top;
        } else if top + ROW > level.scroll + list_height {
            level.scroll = top + ROW - list_height;
        }
        self.clamp_scroll();
    }

    /// Marks row `index` and keeps it in view.
    fn select_row(&mut self, index: usize) -> PopupReply {
        self.level_mut().current = Some(Target::Row(index));
        self.reveal_row(index);
        PopupReply::Relayout
    }

    /// Moves the selection by a key.
    fn select(&mut self, key: Key) -> PopupReply {
        let count = self.items().len();
        if count == 0 {
            return PopupReply::Nothing;
        }
        let page = (self.view.list_height / ROW).floor().max(1.0) as usize;
        let current = match self.level().current {
            Some(Target::Row(i)) => Some(i),
            _ => None,
        };
        let next = match (key, current) {
            (Key::Home, _) | (Key::Down, None) => 0,
            (Key::End, _) | (Key::Up, None) => count - 1,
            (Key::Down, Some(i)) => (i + 1).min(count - 1),
            (Key::Up, Some(i)) => i.saturating_sub(1),
            (Key::PageDown, i) => i.map_or(0, |i| i + page).min(count - 1),
            (Key::PageUp, i) => i.map_or(0, |i| i.saturating_sub(page)),
            _ => return PopupReply::Nothing,
        };
        self.select_row(next)
    }

    /// Jumps to the first name starting with what was typed; a character that
    /// matches nothing with the earlier ones starts a new name.
    fn type_ahead(&mut self, c: char, now: Instant) -> PopupReply {
        if self
            .typed_at
            .is_none_or(|at| now.saturating_duration_since(at) > TYPE_AHEAD)
        {
            self.typed.clear();
        }
        self.typed_at = Some(now);
        self.typed.push(c);
        let find = |prefix: &str| {
            let prefix = prefix.to_lowercase();
            self.items()
                .iter()
                .position(|i| i.name.to_lowercase().starts_with(&prefix))
        };
        let found = match find(&self.typed) {
            Some(i) => Some(i),
            None => {
                let single = c.to_string();
                let i = find(&single);
                self.typed = single;
                i
            }
        };
        match found {
            Some(i) => self.select_row(i),
            None => PopupReply::Nothing,
        }
    }

    /// Starts sliding the shown list away, into a subfolder (`forward`) or back out.
    fn start_slide(&mut self, forward: bool, cx: &PopupCtx) {
        self.glide = None;
        self.slide = cx.animate.then(|| Slide {
            start: cx.now,
            forward,
            rows: std::mem::take(&mut self.view.rows),
            scroll: self.level().scroll,
            message: self.view.message.take(),
            progress: 0.0,
        });
    }

    /// Goes into the folder of row `index`.
    fn enter(&mut self, index: usize, cx: &PopupCtx) -> PopupReply {
        let Some(item) = self.items().get(index).filter(|i| i.folder).cloned() else {
            return PopupReply::Nothing;
        };
        // Coming back, the folder gone into is marked.
        self.level_mut().current = Some(Target::Row(index));
        self.start_slide(true, cx);
        self.levels.push(Level::new(item.folders(), item.name));
        PopupReply::Relayout
    }

    /// Goes back to the folder above, as it was left.
    fn back(&mut self, cx: &PopupCtx) -> PopupReply {
        if self.levels.len() < 2 {
            return PopupReply::Nothing;
        }
        self.start_slide(false, cx);
        self.levels.pop();
        PopupReply::Relayout
    }

    /// Scrolls by `delta` px, gliding there when transitions animate.
    fn scroll_by(&mut self, delta: f32, cx: &PopupCtx) -> PopupReply {
        let max = self.max_scroll();
        let from = self.level().scroll;
        let to = (self.glide.as_ref().map_or(from, |g| g.to) + delta).clamp(0.0, max);
        if to == from {
            return PopupReply::Nothing;
        }
        if cx.animate {
            self.glide = Some(Glide {
                from,
                to,
                start: cx.now,
            });
        } else {
            self.level_mut().scroll = to;
        }
        PopupReply::Relayout
    }

    /// Opens (or with `alt`, reveals) `target`, goes into a folder, or back.
    fn activate(&mut self, target: Target, alt: bool, cx: &PopupCtx) -> PopupReply {
        let path = match target {
            Target::Back => return self.back(cx),
            Target::Header => match self.level().folders.first() {
                Some(folder) => folder.clone(),
                None => return PopupReply::Nothing,
            },
            Target::Row(i) => match self.items().get(i) {
                Some(item) if item.folder && !alt => return self.enter(i, cx),
                Some(item) => item.path.clone(),
                None => return PopupReply::Nothing,
            },
        };
        if alt {
            cx.platform.reveal(&path);
        } else {
            cx.platform.open(&path);
        }
        PopupReply::Close
    }

    /// The message the list shows instead of rows: that the folder is empty or cannot be read, or
    /// *Loading…*.
    fn message(&self) -> Option<&'static str> {
        let level = self.level();
        match &level.listing {
            Some(Listing::Pending { .. }) if level.loading => Some("folderBrowser.loading"),
            Some(Listing::Ready(items)) if items.is_empty() => Some("folderBrowser.empty"),
            Some(Listing::Failed) => Some("folderBrowser.failed"),
            _ => None,
        }
    }

    /// Moves the animations on to `now`; returns whether one still runs.
    fn animate(&mut self, now: Instant) -> bool {
        if let Some(slide) = &mut self.slide {
            let t = progress(slide.start, SLIDE, now);
            slide.progress = Easing::Decelerate.apply(t);
            if t >= 1.0 {
                self.slide = None;
            }
        }
        if let Some(glide) = &self.glide {
            let t = progress(glide.start, GLIDE, now);
            let scroll = glide.from + (glide.to - glide.from) * Easing::Decelerate.apply(t);
            if t >= 1.0 {
                self.glide = None;
            }
            self.level_mut().scroll = scroll;
        }
        self.slide.is_some() || self.glide.is_some()
    }
}

/// Draws `rows` of a list scrolled by `scroll`, shifted `dx` sideways (a slide), with row
/// `current` highlighted; on whole physical px wherever they are.
fn draw_rows(
    canvas: &mut dyn Canvas,
    list: RectF,
    rows: &[RowView],
    (scroll, dx): (f32, f32),
    current: Option<usize>,
    (highlight, color): (Color, Color),
) {
    for (index, icon, name) in rows {
        let edge = |row: usize| canvas.snap(list.top + row as f32 * ROW - scroll);
        let (top, bottom) = (edge(*index), edge(*index + 1));
        let left = canvas.snap(list.left + dx);
        if current == Some(*index) {
            canvas.fill_rect(
                RectF::new(left, top, left + list.width(), bottom),
                highlight,
            );
        }
        if let Some(icon) = icon {
            popup_list::draw_icon(canvas, icon, PointF::new(left, top));
        }
        let y = centered(canvas, top, ROW, name);
        canvas.draw_text(name, PointF::new(canvas.snap(left + TEXT_X), y), color);
    }
}

impl Popup for FolderBrowser {
    fn kind(&self) -> &'static str {
        "folder-browser"
    }

    /// The folder it shows now.
    fn name(&self) -> String {
        self.level().title.clone()
    }

    fn align(&self) -> PopupAlign {
        PopupAlign::LeftEdge
    }

    fn layout(&mut self, cx: &PopupCtx) -> SizeF {
        if self.level().listing.is_none() {
            let level = self.level();
            let rx = list(
                level.folders.clone(),
                self.show_hidden,
                Arc::clone(cx.platform),
                cx.waker.clone(),
            );
            let level = self.level_mut();
            level.listing = Some(Listing::Pending { rx, since: cx.now });
            level.receive(FIRST_WAIT);
        }
        let width = cx.whole_px(self.width.max(MIN_WIDTH).min(cx.room.width));
        let height = cx.whole_px(self.height.max(MIN_HEIGHT).min(cx.room.height));
        let list_height = (height - LIST_TOP).max(ROW);
        self.view.size = SizeF::new(width, LIST_TOP + list_height);
        self.view.list_height = list_height;
        let animating = self.animate(cx.now);
        self.frame_at = animating.then(|| cx.now + FRAME);
        self.clamp_scroll();

        let style = TextStyle::new(&cx.theme.popup_font, cx.theme.popup_font_size);
        let nested = self.levels.len() > 1;
        let back = if nested { BACK_WIDTH } else { 0.0 };
        let header = style
            .clone()
            .max_width((width - 2.0 * INSET - back).max(1.0));
        self.view.header = Some(cx.text.layout(&self.level().title, &header));
        let tint = cx.theme.popup_text;
        let px = icon::physical(ICON, cx.scale);
        self.view.back = nested
            .then(|| BACK.render(px).map(|b| b.tinted(tint)))
            .flatten();

        let row_style = style.clone().max_width((width - TEXT_X - INSET).max(1.0));
        let items = self.items();
        let scroll = self.level().scroll;
        let first = (scroll / ROW).floor() as usize;
        let last = (((scroll + list_height) / ROW).ceil() as usize).min(items.len());
        let rows: Vec<RowView> = (first..last.max(first))
            .map(|i| {
                let item = &items[i];
                let icon = match cx.icons.shell_icon(&item.path, px) {
                    Fetched::Ready(icon) => Some(icon),
                    Fetched::Loading => None,
                    Fetched::None => built_in_icon(item).render(px).map(|b| b.tinted(tint)),
                };
                (i, icon, cx.text.layout(&item.name, &row_style))
            })
            .collect();
        self.view.rows = rows;
        let loading = matches!(
            &self.level().listing,
            Some(Listing::Pending { since, .. })
                if cx.now.saturating_duration_since(*since) >= LOADING_AFTER
        );
        self.level_mut().loading = loading;
        self.view.message = self.message().map(|key| cx.text.layout(&t(key), &style));
        self.view.size
    }

    fn draw(&self, canvas: &mut dyn Canvas, origin: PointF, theme: &Theme) {
        let view = &self.view;
        let width = view.size.width;
        let current = self.level().current;
        let back = view.back.is_some();
        let back_left = origin.x + width - BACK_WIDTH;
        let header_right = if back { back_left } else { origin.x + width };
        let header_band =
            |left: f32, right: f32| RectF::new(left, origin.y, right, origin.y + HEADER);
        match current {
            Some(Target::Header) => {
                canvas.fill_rect(header_band(origin.x, header_right), theme.popup_highlight);
            }
            Some(Target::Back) if back => {
                canvas.fill_rect(
                    header_band(back_left, origin.x + width),
                    theme.popup_highlight,
                );
            }
            _ => {}
        }
        if let Some(header) = &view.header {
            let y = centered(canvas, origin.y, HEADER, header);
            canvas.draw_text(header, PointF::new(origin.x + INSET, y), theme.popup_text);
        }
        if let Some(icon) = &view.back {
            popup_list::draw_icon(canvas, icon, PointF::new(back_left, origin.y));
        }
        popup_list::draw_separator(
            canvas,
            PointF::new(origin.x, origin.y + HEADER),
            width,
            theme.popup_strong_text,
        );
        let list = RectF::new(
            origin.x,
            origin.y + LIST_TOP,
            origin.x + width,
            origin.y + LIST_TOP + view.list_height,
        );
        canvas.push_clip(list);
        // Sliding: the new list comes in from the side the old one leaves to.
        let (incoming, outgoing) = match &self.slide {
            Some(slide) => {
                let side = if slide.forward { 1.0 } else { -1.0 };
                (
                    side * (1.0 - slide.progress) * width,
                    -side * slide.progress * width,
                )
            }
            None => (0.0, 0.0),
        };
        let colors = (theme.popup_highlight, theme.popup_text);
        if let Some(slide) = &self.slide {
            draw_rows(
                canvas,
                list,
                &slide.rows,
                (slide.scroll, outgoing),
                None,
                colors,
            );
            if let Some(message) = &slide.message {
                let x = canvas.snap(list.left + outgoing + (width - message.width()) / 2.0);
                let y = centered(canvas, list.top, view.list_height, message);
                canvas.draw_text(message, PointF::new(x, y), theme.popup_text);
            }
        }
        let row = match current {
            Some(Target::Row(i)) => Some(i),
            _ => None,
        };
        let scroll = self.level().scroll;
        draw_rows(canvas, list, &view.rows, (scroll, incoming), row, colors);
        if let Some(message) = &view.message {
            let x = canvas.snap(list.left + incoming + (width - message.width()) / 2.0);
            let y = centered(canvas, list.top, view.list_height, message);
            canvas.draw_text(message, PointF::new(x, y), theme.popup_text);
        }
        canvas.pop();
    }

    fn input(&mut self, input: &PopupInput, cx: &PopupCtx) -> PopupReply {
        match input {
            PopupInput::PointerMove(at) => {
                if let Some(resize) = self.resize {
                    return self.drag(resize, *at, cx);
                }
                self.hover_grip = self.grip_at(*at, cx);
                let target = self.target_at(*at).filter(|_| self.hover_grip.is_none());
                if target.is_some() && target != self.level().current {
                    self.level_mut().current = target;
                    return PopupReply::Redraw;
                }
                PopupReply::Nothing
            }
            PopupInput::PointerLeave => {
                if self.resize.is_none() {
                    self.hover_grip = None;
                }
                PopupReply::Nothing
            }
            PopupInput::PointerDown {
                button: PointerButton::Left,
                at,
                ..
            } => {
                if let Some(grip) = self.grip_at(*at, cx) {
                    let grab = self.grab(grip, *at, cx);
                    self.resize = Some(Resize { grip, grab });
                    self.pressed = None;
                } else {
                    self.pressed = self.target_at(*at);
                }
                PopupReply::Nothing
            }
            PopupInput::PointerUp {
                button: PointerButton::Left,
                at,
                modifiers,
            } => {
                if self.resize.take().is_some() {
                    self.resized = true;
                    self.hover_grip = self.grip_at(*at, cx);
                    return PopupReply::Nothing;
                }
                match (self.pressed.take(), self.target_at(*at)) {
                    (Some(pressed), Some(target)) if pressed == target => {
                        self.activate(target, modifiers.alt, cx)
                    }
                    _ => PopupReply::Nothing,
                }
            }
            PopupInput::CaptureLost => {
                if self.resize.take().is_some() {
                    self.resized = true;
                }
                PopupReply::Nothing
            }
            PopupInput::Wheel { lines, .. } => self.scroll_by(-lines * ROW, cx),
            PopupInput::Key {
                key: Key::Enter,
                modifiers,
            } => match self.level().current {
                Some(target) => self.activate(target, modifiers.alt, cx),
                None => PopupReply::Nothing,
            },
            PopupInput::Key {
                key: Key::Right, ..
            } => match self.level().current {
                Some(Target::Row(i)) => self.enter(i, cx),
                _ => PopupReply::Nothing,
            },
            PopupInput::Key {
                key: Key::Left | Key::Backspace,
                ..
            } => self.back(cx),
            PopupInput::Key { key, .. } => self.select(*key),
            PopupInput::Char(c) => self.type_ahead(*c, cx.now),
            _ => PopupReply::Nothing,
        }
    }

    /// The next animation frame, or when *Loading…* is due.
    fn wake_at(&self) -> Option<Instant> {
        let level = self.level();
        let loading = match &level.listing {
            Some(Listing::Pending { since, .. }) if !level.loading => Some(*since + LOADING_AFTER),
            _ => None,
        };
        [self.frame_at, loading].into_iter().flatten().min()
    }

    fn on_wake(&mut self, _cx: &PopupCtx) -> PopupReply {
        PopupReply::Relayout
    }

    /// The current folder's items, by path, in view where the list shows them;
    /// or the message it shows instead.
    fn accessible(&self) -> AccessiblePopup {
        let width = self.view.size.width;
        let list = (LIST_TOP, LIST_TOP + self.view.list_height);
        let scroll = self.level().scroll;
        let mut rows: Vec<AccessibleRow> = self
            .items()
            .iter()
            .enumerate()
            .map(|(i, item)| {
                let top = LIST_TOP + i as f32 * ROW - scroll;
                let (top, bottom) = (top.max(list.0), (top + ROW).min(list.1));
                AccessibleRow {
                    id: item.path.clone(),
                    name: item.name.clone(),
                    rect: (bottom > top).then(|| RectF::new(0.0, top, width, bottom)),
                }
            })
            .collect();
        if rows.is_empty()
            && let Some(key) = self.message()
        {
            rows.push(AccessibleRow {
                id: String::new(),
                name: t(key),
                rect: Some(RectF::new(0.0, list.0, width, list.1)),
            });
        }
        let selected = match self.level().current {
            Some(Target::Row(i)) if i < self.items().len() => Some(i),
            _ => None,
        };
        AccessiblePopup {
            name: String::new(),
            rows,
            selected,
        }
    }

    /// Marks the item with path `id` and scrolls it into view.
    fn accessible_select(&mut self, id: &str) -> PopupReply {
        match self.items().iter().position(|item| item.path == id) {
            Some(i) => self.select_row(i),
            None => PopupReply::Nothing,
        }
    }

    fn poll(&mut self, _cx: &PopupCtx) -> PopupReply {
        if self.level_mut().receive(Duration::ZERO) {
            PopupReply::Relayout
        } else {
            PopupReply::Nothing
        }
    }

    fn cursor(&self) -> PopupCursor {
        match self.resize.map(|r| r.grip).or(self.hover_grip) {
            Some(Grip::Width) => PopupCursor::ResizeWidth,
            Some(Grip::Height) => PopupCursor::ResizeHeight,
            None => PopupCursor::Arrow,
        }
    }

    fn captures(&self) -> bool {
        self.resize.is_some()
    }

    /// The dragged size, as `popupWidth` and `popupHeight`.
    fn take_props(&mut self) -> Option<Props> {
        if !std::mem::take(&mut self.resized) {
            return None;
        }
        let mut props = Props::new();
        props.insert("popupWidth".into(), Value::from(self.width.round() as i64));
        props.insert(
            "popupHeight".into(),
            Value::from(self.height.round() as i64),
        );
        Some(props)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::Cell;
    use std::fs;

    use super::*;
    use crate::platform::Modifiers;
    use crate::platform::recording::{FixedMetrics, RecordingCanvas};
    use crate::sensors::NoIcons;
    use crate::sensors::test_support::theme;
    use crate::test_util::FakePlatform;

    fn entry(name: &str, folder: bool, listed: Listed) -> DirItem {
        DirItem {
            name: name.into(),
            path: format!("C:\\Data\\{name}"),
            folder,
            listed,
        }
    }

    #[test]
    fn folders_first_in_natural_order_and_what_the_shell_lists() {
        use Listed::{Always, Never, WithHidden};
        let entries = vec![
            entry("file 10", false, Always),
            entry("Zeta", true, Always),
            entry("file 2", false, Always),
            entry("bin", true, Never),
            entry("alpha", true, Always),
            entry("cache", true, WithHidden),
            entry("Draft", false, WithHidden),
            entry("settings", false, Never),
        ];
        let names = |show_hidden| {
            prepare(entries.clone(), show_hidden, crate::platform::natural_cmp)
                .into_iter()
                .map(|i| i.name)
                .collect::<Vec<_>>()
        };
        assert_eq!(names(false), ["alpha", "Zeta", "file 2", "file 10"]);
        assert_eq!(
            names(true),
            ["alpha", "cache", "Zeta", "Draft", "file 2", "file 10"]
        );
    }

    /// A folder with two subfolders (one holding a file) and three files, one of them hidden.
    pub(crate) fn sample_folder() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("a temporary folder");
        for folder in ["Projects", "archive"] {
            fs::create_dir(dir.path().join(folder)).expect("a folder");
        }
        fs::write(dir.path().join("Projects").join("plan.txt"), b"x").expect("a file");
        for file in ["report 10.pdf", "report 2.pdf", "Editor.lnk", ".hidden"] {
            fs::write(dir.path().join(file), b"x").expect("a file");
        }
        dir
    }

    pub(crate) struct Harness {
        pub platform: Arc<FakePlatform>,
        shared: Arc<dyn Platform>,
        theme: Theme,
        waker: UiWaker,
        pub scale: f32,
        pub room: SizeF,
        pub edge: Edge,
        pub free_left: bool,
        pub animate: bool,
        pub now: Cell<Instant>,
    }

    impl Harness {
        pub fn new() -> Self {
            let platform = Arc::new(FakePlatform::default());
            Self {
                shared: Arc::clone(&platform) as Arc<dyn Platform>,
                platform,
                theme: theme(),
                waker: UiWaker::new(|| {}),
                scale: 1.0,
                room: SizeF::new(1000.0, 1000.0),
                edge: Edge::Bottom,
                free_left: false,
                animate: false,
                now: Cell::new(Instant::now()),
            }
        }

        pub fn ctx(&self) -> PopupCtx<'_> {
            PopupCtx {
                theme: &self.theme,
                text: &FixedMetrics,
                scale: self.scale,
                platform: &self.shared,
                icons: &NoIcons,
                waker: &self.waker,
                room: self.room,
                edge: self.edge,
                free_left: self.free_left,
                animate: self.animate,
                numbers: Default::default(),
                now: self.now.get(),
            }
        }

        /// Moves the clock on.
        pub fn wait(&self, ms: u64) {
            self.now.set(self.now.get() + Duration::from_millis(ms));
        }
    }

    fn browser(folder: &str) -> FolderBrowser {
        FolderBrowser::new(Options {
            folders: vec![folder.into()],
            title: "Data".into(),
            show_hidden: false,
            width: 240.0,
            height: 320.0,
        })
    }

    fn drawn(browser: &FolderBrowser) -> String {
        let mut canvas = RecordingCanvas::new(1.0);
        browser.draw(&mut canvas, PointF::new(0.0, 0.0), &theme());
        canvas.dump()
    }

    fn texts(dump: &str) -> Vec<String> {
        dump.lines()
            .filter_map(|l| l.split('"').nth(1).map(str::to_owned))
            .collect()
    }

    fn key(key: Key) -> PopupInput {
        PopupInput::Key {
            key,
            modifiers: Modifiers::default(),
        }
    }

    fn row(i: usize) -> PointF {
        PointF::new(50.0, LIST_TOP + i as f32 * ROW + 5.0)
    }

    fn click(b: &mut FolderBrowser, h: &Harness, at: PointF, alt: bool) -> PopupReply {
        let modifiers = Modifiers {
            alt,
            ..Modifiers::default()
        };
        let down = PopupInput::PointerDown {
            button: PointerButton::Left,
            at,
            modifiers,
        };
        b.input(&down, &h.ctx());
        let up = PopupInput::PointerUp {
            button: PointerButton::Left,
            at,
            modifiers,
        };
        b.input(&up, &h.ctx())
    }

    #[test]
    fn lists_the_folder_under_its_title() {
        let h = Harness::new();
        let dir = sample_folder();
        let mut b = browser(&dir.path().to_string_lossy());
        assert_eq!(b.layout(&h.ctx()), SizeF::new(240.0, 320.0));
        assert_eq!(
            texts(&drawn(&b)),
            [
                "Data",
                "archive",
                "Projects",
                "Editor.lnk",
                "report 2.pdf",
                "report 10.pdf"
            ]
        );
        let dump = drawn(&b);
        // The line in the 8 px below the header, in the strong text color; rows clipped to the
        // list.
        assert!(dump.contains("fill rect 0,32 240×1 #3A8ADB"), "{dump}");
        assert!(dump.contains("clip 0,36 240×284"), "{dump}");
        // The title starts where the icons do, the names after them.
        assert!(dump.contains("text \"Data\" Segoe UI Variable Text 400 12px at 4,"));
        assert!(dump.contains("bitmap 20×20 into 4,40 20×20"), "{dump}");
        assert!(dump.contains("text \"archive\" Segoe UI Variable Text 400 12px at 32,"));
        assert_eq!(b.kind(), "folder-browser");
        assert_eq!(b.align(), PopupAlign::LeftEdge);
    }

    /// Where the shell has no icon: the folder, the file, and the globe for an internet
    /// shortcut, tinted with the popup's text color.
    #[test]
    fn rows_without_a_shell_icon_show_the_built_in_ones() {
        let h = Harness::new();
        let dir = tempfile::tempdir().expect("a temporary folder");
        fs::create_dir(dir.path().join("Tools")).expect("a folder");
        for file in ["notes.txt", "Site.URL", "Editor.lnk"] {
            fs::write(dir.path().join(file), b"x").expect("a file");
        }
        let mut b = browser(&dir.path().to_string_lossy());
        b.layout(&h.ctx());
        let px = icon::physical(ICON, 1.0);
        let drawn = |icon: BuiltIn| icon.render(px).map(|b| b.tinted(theme().popup_text));
        let rows: Vec<(&str, Option<&Bitmap>)> = b
            .view
            .rows
            .iter()
            .map(|(i, icon, _)| (b.items()[*i].name.as_str(), icon.as_ref()))
            .collect();
        let (folder, file, globe) = (drawn(FOLDER), drawn(FILE), drawn(GLOBE));
        assert_eq!(
            rows,
            [
                ("Tools", folder.as_ref()),
                ("Editor.lnk", file.as_ref()),
                ("notes.txt", file.as_ref()),
                ("Site.URL", globe.as_ref()),
            ]
        );
        assert!(globe.is_some() && globe != file);
    }

    #[test]
    fn screen_readers_list_the_items_and_mark_them() {
        let h = Harness::new();
        let dir = tempfile::tempdir().expect("a temporary folder");
        let mut b = browser(&dir.path().to_string_lossy());
        b.layout(&h.ctx());
        // Empty: the message is the only row, marked never.
        let empty = b.accessible();
        assert_eq!(empty.rows.len(), 1);
        assert_eq!(empty.rows[0].name, "This folder is empty");
        assert_eq!(empty.selected, None);
        assert_eq!(b.accessible_select(""), PopupReply::Nothing);

        // 20 files in a list 284 px tall: rows 11 and later are out of view, 10 is cut.
        for i in 0..20 {
            fs::write(dir.path().join(format!("f{i:02}")), b"x").expect("a file");
        }
        let mut b = browser(&dir.path().to_string_lossy());
        b.layout(&h.ctx());
        let list = b.accessible();
        assert_eq!(list.rows.len(), 20);
        assert_eq!(list.rows[0].name, "f00");
        let path = |i: usize| {
            dir.path()
                .join(format!("f{i:02}"))
                .to_string_lossy()
                .into_owned()
        };
        assert_eq!(list.rows[0].id, path(0));
        assert_eq!(list.rows[0].rect, Some(RectF::new(0.0, 36.0, 240.0, 64.0)));
        assert_eq!(
            list.rows[10].rect,
            Some(RectF::new(0.0, 316.0, 240.0, 320.0))
        );
        assert_eq!(list.rows[11].rect, None);
        assert_eq!(list.selected, None);
        // The keys mark a row; a screen reader can too, which scrolls it into view.
        b.input(&key(Key::Down), &h.ctx());
        assert_eq!(b.accessible().selected, Some(0));
        assert_eq!(b.accessible_select(&path(19)), PopupReply::Relayout);
        b.layout(&h.ctx());
        let list = b.accessible();
        assert_eq!(list.selected, Some(19));
        assert_eq!(
            list.rows[19].rect,
            Some(RectF::new(0.0, 292.0, 240.0, 320.0))
        );
        assert_eq!(list.rows[0].rect, None, "scrolled away");
        assert_eq!(b.accessible_select("elsewhere"), PopupReply::Nothing);
        // The header marked: no row is.
        b.input(&PopupInput::PointerMove(PointF::new(10.0, 10.0)), &h.ctx());
        assert_eq!(b.accessible().selected, None);
    }

    #[test]
    fn merges_same_named_folders_and_keeps_the_first_file() {
        let item = |name: &str, root: &str, folder| Item {
            name: name.into(),
            path: format!("{root}\\{name}"),
            folder,
            also: Vec::new(),
        };
        let user = vec![item("Tools", "U", true), item("Notes", "U", false)];
        let all = vec![
            item("tools", "A", true),
            item("notes", "A", false),
            item("Accessories", "A", true),
            item("Edge", "A", false),
        ];
        let merged = merge(vec![user, all], crate::platform::natural_cmp);
        let view: Vec<_> = merged
            .iter()
            .map(|i| (i.path.as_str(), i.also.clone()))
            .collect();
        assert_eq!(
            view,
            [
                ("A\\Accessories", vec![]),
                ("U\\Tools", vec!["A\\tools".to_owned()]),
                ("A\\Edge", vec![]),
                ("U\\Notes", vec![]),
            ]
        );
        // Two files that only look the same, their extensions left out, both stay.
        let named = |path: &str| Item {
            name: "Setup".into(),
            path: path.into(),
            folder: false,
            also: Vec::new(),
        };
        let lists = [r"U\Setup.lnk", r"A\Setup.txt", r"A\setup.LNK"].map(|p| vec![named(p)]);
        let merged = merge(lists.into(), crate::platform::natural_cmp);
        let paths: Vec<&str> = merged.iter().map(|i| i.path.as_str()).collect();
        assert_eq!(paths, [r"U\Setup.lnk", r"A\Setup.txt"]);
    }

    /// Folders shown under translated names merge by those on disk, and sort by the shown ones.
    #[test]
    fn translated_folders_merge_by_their_names_on_disk() {
        let folder = |name: &str, path: &str| Item {
            name: name.into(),
            path: path.into(),
            folder: true,
            also: Vec::new(),
        };
        let user = vec![
            folder("Zubehör", r"U\Accessories"),
            folder("Autostart", r"U\Startup"),
        ];
        let all = vec![
            folder("Accessories", r"A\accessories"),
            folder("Autostart", r"A\Autostart"),
        ];
        let merged = merge(vec![user, all], crate::platform::natural_cmp);
        assert_eq!(
            merged,
            [
                folder("Autostart", r"U\Startup"),
                folder("Autostart", r"A\Autostart"),
                Item {
                    also: vec![r"A\accessories".into()],
                    ..folder("Zubehör", r"U\Accessories")
                },
            ]
        );
    }

    #[test]
    fn a_translated_folder_goes_by_the_name_shown() {
        let h = Harness::new();
        let mut b = browser(r"C:\Data");
        let entries = [
            ("Zubehör", "Accessories"),
            ("Musik", "Music"),
            ("Autostart", "Startup"),
        ]
        .map(|(shown, name)| DirItem {
            name: shown.into(),
            ..entry(name, true, Listed::Always)
        });
        let items = prepare(entries.into(), false, crate::platform::natural_cmp);
        b.level_mut().listing = Some(Listing::Ready(items));
        b.layout(&h.ctx());
        assert_eq!(texts(&drawn(&b)), ["Data", "Autostart", "Musik", "Zubehör"]);
        // Typing finds it, and inside it the header has its name; it is listed by its path.
        b.input(&PopupInput::Char('z'), &h.ctx());
        assert_eq!(b.level().current, Some(Target::Row(2)));
        assert_eq!(b.input(&key(Key::Enter), &h.ctx()), PopupReply::Relayout);
        assert_eq!(b.name(), "Zubehör");
        assert_eq!(b.level().folders, [r"C:\Data\Accessories"]);
    }

    #[test]
    fn merged_folders_list_their_union() {
        let h = Harness::new();
        let user = tempfile::tempdir().expect("a temporary folder");
        let all = tempfile::tempdir().expect("a temporary folder");
        for root in [&user, &all] {
            fs::create_dir(root.path().join("Tools")).expect("a folder");
        }
        fs::write(user.path().join("Tools").join("Mine.lnk"), b"x").expect("a file");
        fs::write(all.path().join("Tools").join("Shared.lnk"), b"x").expect("a file");
        fs::write(all.path().join("Tools").join("mine.lnk"), b"x").expect("a file");
        fs::write(all.path().join("Edge.lnk"), b"x").expect("a file");
        let path = |dir: &tempfile::TempDir| dir.path().to_string_lossy().into_owned();
        let mut b = FolderBrowser::new(Options {
            folders: vec![path(&user), path(&all), path(&user).replace("tmp", "gone")],
            title: "Start Menu".into(),
            show_hidden: false,
            width: 240.0,
            height: 320.0,
        });
        b.layout(&h.ctx());
        assert_eq!(texts(&drawn(&b)), ["Start Menu", "Tools", "Edge.lnk"]);
        assert_eq!(click(&mut b, &h, row(0), false), PopupReply::Relayout);
        b.layout(&h.ctx());
        assert_eq!(texts(&drawn(&b)), ["Tools", "Mine.lnk", "Shared.lnk"]);
        // The header opens the user's folder.
        assert_eq!(
            click(&mut b, &h, PointF::new(10.0, 10.0), false),
            PopupReply::Close
        );
        assert_eq!(
            h.platform.log(),
            [format!(
                "open {}",
                user.path().join("Tools").to_string_lossy()
            )]
        );
    }

    #[test]
    fn empty_missing_and_long_folders() {
        let h = Harness::new();
        let dir = tempfile::tempdir().expect("a temporary folder");
        let mut empty = browser(&dir.path().to_string_lossy());
        empty.layout(&h.ctx());
        assert_eq!(texts(&drawn(&empty)), ["Data", "This folder is empty"]);
        let mut missing = browser(&dir.path().join("gone").to_string_lossy());
        missing.layout(&h.ctx());
        assert_eq!(texts(&drawn(&missing)), ["Data", "Missing or no access"]);
        // 40 files in a popup 320 px tall: the list scrolls.
        for i in 0..40 {
            fs::write(dir.path().join(format!("f{i}")), b"x").expect("a file");
        }
        let mut long = browser(&dir.path().to_string_lossy());
        long.layout(&h.ctx());
        assert_eq!(long.max_scroll(), 40.0 * 28.0 - 284.0);
        let wheel = PopupInput::Wheel {
            lines: -3.0,
            at: PointF::new(10.0, 100.0),
        };
        assert_eq!(long.input(&wheel, &h.ctx()), PopupReply::Relayout);
        assert_eq!(long.level().scroll, 84.0, "without animations: at once");
        long.layout(&h.ctx());
        assert_eq!(texts(&drawn(&long))[1], "f3", "scrolled by three rows");
        // Less room: a smaller popup.
        let h = Harness {
            room: SizeF::new(200.0, 150.0),
            ..Harness::new()
        };
        assert_eq!(long.layout(&h.ctx()), SizeF::new(200.0, 150.0));
    }

    #[test]
    fn the_wheel_scrolls_smoothly() {
        let h = Harness {
            animate: true,
            ..Harness::new()
        };
        let dir = tempfile::tempdir().expect("a temporary folder");
        for i in 0..40 {
            fs::write(dir.path().join(format!("f{i}")), b"x").expect("a file");
        }
        let mut b = browser(&dir.path().to_string_lossy());
        b.layout(&h.ctx());
        let wheel = |lines| PopupInput::Wheel {
            lines,
            at: PointF::new(10.0, 100.0),
        };
        b.input(&wheel(-3.0), &h.ctx());
        b.input(&wheel(-3.0), &h.ctx());
        assert!(
            b.wake_at().is_none(),
            "the first frame comes with the layout"
        );
        h.wait(50);
        b.layout(&h.ctx());
        let halfway = b.level().scroll;
        assert!(halfway > 84.0 && halfway < 168.0, "{halfway}");
        assert!(b.wake_at().is_some(), "another frame");
        h.wait(60);
        b.layout(&h.ctx());
        assert_eq!(b.level().scroll, 168.0, "two turns of three lines");
        assert!(b.wake_at().is_none());
    }

    #[test]
    fn hover_click_and_alt_click() {
        let h = Harness::new();
        let dir = sample_folder();
        let mut b = browser(&dir.path().to_string_lossy());
        b.layout(&h.ctx());
        assert_eq!(
            b.input(&PopupInput::PointerMove(row(1)), &h.ctx()),
            PopupReply::Redraw
        );
        let dump = drawn(&b);
        assert!(dump.contains("fill rect 0,64 240×28 #FFFFFF/34%"), "{dump}");
        let path = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
        assert_eq!(click(&mut b, &h, row(3), false), PopupReply::Close);
        assert_eq!(click(&mut b, &h, row(4), true), PopupReply::Close);
        assert_eq!(
            click(&mut b, &h, row(1), true),
            PopupReply::Close,
            "Alt: reveal"
        );
        assert_eq!(
            click(&mut b, &h, PointF::new(10.0, 10.0), false),
            PopupReply::Close
        );
        assert_eq!(
            h.platform.log(),
            [
                format!("open {}", path("report 2.pdf")),
                format!("reveal {}", path("report 10.pdf")),
                format!("reveal {}", path("Projects")),
                format!("open {}", dir.path().to_string_lossy()),
            ]
        );
        // Below the last row: nothing.
        assert_eq!(click(&mut b, &h, row(7), false), PopupReply::Nothing);
    }

    #[test]
    fn goes_into_folders_and_back_with_a_slide() {
        let h = Harness {
            animate: true,
            ..Harness::new()
        };
        let dir = sample_folder();
        let mut b = browser(&dir.path().to_string_lossy());
        b.layout(&h.ctx());
        b.input(&key(Key::Down), &h.ctx());
        // A click on Projects goes into it; the lists slide left.
        assert_eq!(click(&mut b, &h, row(1), false), PopupReply::Relayout);
        b.layout(&h.ctx());
        let dump = drawn(&b);
        assert_eq!(
            texts(&dump),
            [
                "Projects",
                "archive",
                "Projects",
                "Editor.lnk",
                "report 2.pdf",
                "report 10.pdf",
                "plan.txt"
            ]
        );
        assert!(b.view.back.is_some(), "a Back button");
        h.wait(125);
        b.layout(&h.ctx());
        assert!(
            b.slide.as_ref().is_some_and(|s| s.progress > 0.5),
            "most of the way is done early"
        );
        h.wait(150);
        b.layout(&h.ctx());
        assert!(b.slide.is_none(), "done after 250 ms");
        assert_eq!(texts(&drawn(&b)), ["Projects", "plan.txt"]);
        // Back (Backspace): the folder above, as it was left.
        assert_eq!(
            b.input(&key(Key::Backspace), &h.ctx()),
            PopupReply::Relayout
        );
        h.wait(300);
        b.layout(&h.ctx());
        assert_eq!(texts(&drawn(&b))[0], "Data");
        assert_eq!(
            b.level().current,
            Some(Target::Row(1)),
            "Projects still marked"
        );
        // → goes in, ← comes back; the Back button too.
        assert_eq!(b.input(&key(Key::Right), &h.ctx()), PopupReply::Relayout);
        h.wait(300);
        b.layout(&h.ctx());
        assert_eq!(b.level().title, "Projects");
        assert_eq!(b.input(&key(Key::Left), &h.ctx()), PopupReply::Relayout);
        assert_eq!(
            b.input(&key(Key::Left), &h.ctx()),
            PopupReply::Nothing,
            "at the top"
        );
        b.input(&key(Key::Right), &h.ctx());
        h.wait(300);
        b.layout(&h.ctx());
        let back = PointF::new(240.0 - 10.0, 10.0);
        assert_eq!(click(&mut b, &h, back, false), PopupReply::Relayout);
        assert_eq!(b.level().title, "Data");
        // A file row does not go anywhere with →.
        b.input(&key(Key::End), &h.ctx());
        assert_eq!(b.input(&key(Key::Right), &h.ctx()), PopupReply::Nothing);
    }

    #[test]
    fn the_keyboard_selects_opens_and_jumps_to_names() {
        let h = Harness::new();
        let dir = sample_folder();
        let mut b = browser(&dir.path().to_string_lossy());
        b.layout(&h.ctx());
        assert_eq!(b.input(&key(Key::Down), &h.ctx()), PopupReply::Relayout);
        assert_eq!(b.level().current, Some(Target::Row(0)));
        b.input(&key(Key::End), &h.ctx());
        b.input(&key(Key::Up), &h.ctx());
        assert_eq!(b.level().current, Some(Target::Row(3)));
        // Typing jumps: "E" to Editor.lnk, then "re" (a new name, since "Er" matches nothing) to
        // the first report; after a pause "a" to archive.
        b.input(&PopupInput::Char('E'), &h.ctx());
        assert_eq!(b.level().current, Some(Target::Row(2)));
        b.input(&PopupInput::Char('r'), &h.ctx());
        b.input(&PopupInput::Char('e'), &h.ctx());
        assert_eq!(b.level().current, Some(Target::Row(3)));
        h.wait(1100);
        b.input(&PopupInput::Char('a'), &h.ctx());
        assert_eq!(b.level().current, Some(Target::Row(0)));
        b.input(&key(Key::End), &h.ctx());
        assert_eq!(b.input(&key(Key::Enter), &h.ctx()), PopupReply::Close);
        let opened = dir.path().join("report 10.pdf");
        assert_eq!(
            h.platform.log(),
            [format!("open {}", opened.to_string_lossy())]
        );
    }

    #[test]
    fn grips_resize_and_the_size_is_saved() {
        let h = Harness::new();
        let dir = sample_folder();
        let mut b = browser(&dir.path().to_string_lossy());
        b.layout(&h.ctx());
        assert_eq!(b.cursor(), PopupCursor::Arrow);
        let press = |b: &mut FolderBrowser, h: &Harness, at: PointF| {
            b.input(
                &PopupInput::PointerDown {
                    button: PointerButton::Left,
                    at,
                    modifiers: Modifiers::default(),
                },
                &h.ctx(),
            )
        };
        // Above a bottom bar, lined up on the left: the right edge and the top are free.
        let right = PointF::new(239.0, 100.0);
        b.input(&PopupInput::PointerMove(right), &h.ctx());
        assert_eq!(b.cursor(), PopupCursor::ResizeWidth);
        press(&mut b, &h, right);
        assert!(b.captures());
        let moved = PopupInput::PointerMove(PointF::new(289.0, 100.0));
        assert_eq!(b.input(&moved, &h.ctx()), PopupReply::Relayout);
        assert_eq!(b.layout(&h.ctx()).width, 290.0);
        // Far beyond the room beside the bar: as wide as that.
        b.input(
            &PopupInput::PointerMove(PointF::new(2000.0, 100.0)),
            &h.ctx(),
        );
        assert_eq!(b.layout(&h.ctx()).width, 1000.0);
        b.input(
            &PopupInput::PointerUp {
                button: PointerButton::Left,
                at: PointF::new(2000.0, 100.0),
                modifiers: Modifiers::default(),
            },
            &h.ctx(),
        );
        assert!(!b.captures());
        // The top edge: 50 px up makes it 50 px taller.
        press(&mut b, &h, PointF::new(100.0, 1.0));
        assert_eq!(b.cursor(), PopupCursor::ResizeHeight);
        b.input(
            &PopupInput::PointerMove(PointF::new(100.0, -49.0)),
            &h.ctx(),
        );
        b.input(&PopupInput::CaptureLost, &h.ctx());
        assert_eq!(b.layout(&h.ctx()).height, 370.0);
        let saved = b.take_props().expect("the size is saved");
        assert_eq!(
            Value::Object(saved),
            serde_json::json!({ "popupWidth": 1000, "popupHeight": 370 })
        );
        assert_eq!(b.take_props(), None, "taken once");
        // Below a top bar, lined up on the right: the left edge and the bottom are free.
        let h = Harness {
            edge: Edge::Top,
            free_left: true,
            ..Harness::new()
        };
        let mut b = browser(&dir.path().to_string_lossy());
        b.layout(&h.ctx());
        assert_eq!(
            b.grip_at(PointF::new(1.0, 100.0), &h.ctx()),
            Some(Grip::Width)
        );
        assert_eq!(b.grip_at(PointF::new(239.0, 100.0), &h.ctx()), None);
        // Out to the edge of the bubble, whose padding is around the content; not beyond.
        let pad = h.theme.popup_pad;
        assert_eq!(
            b.grip_at(PointF::new(-pad, 100.0), &h.ctx()),
            Some(Grip::Width)
        );
        assert_eq!(
            b.grip_at(PointF::new(100.0, 320.0 + pad), &h.ctx()),
            Some(Grip::Height)
        );
        assert_eq!(b.grip_at(PointF::new(-pad - 1.0, 100.0), &h.ctx()), None);
        assert_eq!(
            b.grip_at(PointF::new(100.0, 319.0), &h.ctx()),
            Some(Grip::Height)
        );
        // Never narrower than a short name needs, nor lower than four rows.
        press(&mut b, &h, PointF::new(1.0, 100.0));
        b.input(
            &PopupInput::PointerMove(PointF::new(500.0, 100.0)),
            &h.ctx(),
        );
        assert_eq!(b.layout(&h.ctx()).width, 160.0);
        b.input(&PopupInput::CaptureLost, &h.ctx());
        press(&mut b, &h, PointF::new(100.0, 319.0));
        b.input(&PopupInput::PointerMove(PointF::new(100.0, 20.0)), &h.ctx());
        assert_eq!(b.layout(&h.ctx()).height, 36.0 + 4.0 * 28.0);
    }

    #[test]
    fn a_slow_listing_shows_that_it_is_loading() {
        let h = Harness::new();
        let mut b = browser("C:\\Slow");
        let (tx, rx) = mpsc::channel();
        let since = h.now.get();
        b.level_mut().listing = Some(Listing::Pending { rx, since });
        assert_eq!(b.wake_at(), Some(since + LOADING_AFTER));
        h.wait(300);
        b.layout(&h.ctx());
        assert_eq!(texts(&drawn(&b)), ["Data", "Loading…"]);
        assert_eq!(b.wake_at(), None, "shown: no more wake-ups for it");
        assert_eq!(b.poll(&h.ctx()), PopupReply::Nothing);
        let item = Item {
            name: "a".into(),
            path: "C:\\Slow\\a".into(),
            folder: false,
            also: Vec::new(),
        };
        tx.send(Ok(vec![item])).expect("sent");
        assert_eq!(b.poll(&h.ctx()), PopupReply::Relayout);
        b.layout(&h.ctx());
        assert_eq!(texts(&drawn(&b)), ["Data", "a"]);
    }
}

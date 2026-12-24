//! The block of a hover hint (INTERNALS.md, Hints and popups), which every sensor with readings
//! fills in the same way; `bar/hint_block.rs` lays it out.

use super::SensorCtx;
use super::format::{self, Numbers, percent};
use crate::i18n::t;
use crate::look::theme::Theme;
use crate::platform::{Canvas, PointF, SizeF, TextEngine, file_name, without_extension};

/// How a hint names an app or address the user has a click open: a file by its name without the
/// extension, as a Shortcut names its target, a web address by its host, and any other address
/// (`outlookcal:`, `file:///…`) as it is.
pub fn app_name(app: &str) -> String {
    // One letter is a drive.
    let address = app.find(':').is_some_and(|scheme| scheme > 1);
    let name = if address {
        web_host(app).unwrap_or(app)
    } else {
        without_extension(file_name(app))
    };
    name.to_owned()
}

/// The host of a web address; `None` where [`from_host`] gives none.
fn web_host(address: &str) -> Option<&str> {
    from_host(address)?.split(HOST_END).next()
}

/// What ends the host of a web address.
const HOST_END: [char; 3] = ['/', '?', '#'];

/// A web address from its host on, without the scheme, user name and password before it; `None`
/// for one without a host and for other addresses, where the scheme says what follows it.
pub(super) fn from_host(address: &str) -> Option<&str> {
    let (scheme, rest) = address.split_once("://")?;
    if !["http", "https"]
        .iter()
        .any(|web| scheme.eq_ignore_ascii_case(web))
    {
        return None;
    }
    let authority = rest.split(HOST_END).next()?;
    let host = authority.rfind('@').map_or(0, |at| at + 1);
    (host < authority.len()).then(|| &rest[host..])
}

/// What a sensor is about and what its readings are made of: a title with rows of a label and
/// its values under it, and at the end what a click leads to. It says what the bar has no room
/// for, and repeats what the bar shows only where the other values need it.
#[derive(Debug, Default, PartialEq)]
pub struct HintBlock {
    /// The thing itself in full, where the bar has a short name or the user's own title for it.
    pub title: String,
    /// The line under the title: more of a name, how many there are, or what is missing: the
    /// next step where there is one, otherwise the reason.
    pub note: Option<String>,
    /// A picture between the title and the rows.
    pub figure: Option<Box<dyn Figure>>,
    /// What the rows' two values are, where their units do not say it.
    pub heads: Option<[String; 2]>,
    pub rows: Vec<HintRow>,
    /// What a click leads to.
    pub click: Option<HintRow>,
}

/// A picture in a hint, the Date's calendar, that lays itself out and draws itself in the popup
/// font and colors. Screen readers get the text around it.
pub trait Figure {
    /// Lays it out; returns its size, logical px.
    fn layout(&mut self, text: &dyn TextEngine, theme: &Theme) -> SizeF;
    /// Draws it with its top-left corner at `origin`, after [`Figure::layout`].
    fn draw(&self, canvas: &mut dyn Canvas, origin: PointF, theme: &Theme);
}

impl PartialEq for dyn Figure {
    /// Never equal.
    fn eq(&self, _other: &Self) -> bool {
        false
    }
}

impl std::fmt::Debug for dyn Figure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Figure(..)")
    }
}

/// One fact: its label, its value, and beside that the same in another measure, or more of it.
#[derive(Debug, PartialEq)]
pub struct HintRow {
    pub label: String,
    pub value: String,
    pub detail: Option<String>,
}

impl HintBlock {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            ..Self::default()
        }
    }

    pub fn note(mut self, note: impl Into<String>) -> Self {
        self.note = Some(note.into());
        self
    }

    pub fn figure(mut self, figure: Box<dyn Figure>) -> Self {
        self.figure = Some(figure);
        self
    }

    pub fn heads(mut self, value: String, detail: String) -> Self {
        self.heads = Some([value, detail]);
        self
    }

    pub fn row(self, label: String, value: String) -> Self {
        self.facts(label, [Some(value), None])
    }

    /// A row of the values that are known, the first one the main one; none without any.
    pub fn facts(mut self, label: String, values: [Option<String>; 2]) -> Self {
        let mut values = values.into_iter().flatten();
        if let Some(value) = values.next() {
            self.rows.push(HintRow {
                label,
                value,
                detail: values.next(),
            });
        }
        self
    }

    /// The rows of everything that fills up: what is used, which is `share` percent, what is
    /// left, and the total they add up to. The shares are whole and add up to 100.
    pub fn usage(self, used: u64, total: u64, share: f64, numbers: Numbers) -> Self {
        let size = |n: u64| Some(format::bytes(n, numbers));
        let share = share.round();
        let left = total.saturating_sub(used);
        self.facts(
            t("sensor.usage.hint.used"),
            [size(used), Some(percent(share))],
        )
        .facts(
            t("sensor.usage.hint.left"),
            [size(left), Some(percent(100.0 - share))],
        )
        .facts(t("sensor.usage.hint.total"), [size(total), None])
    }

    /// What a click leads to, by its name; only while a click would reach the sensor.
    pub fn click(mut self, cx: &SensorCtx, target: impl FnOnce() -> String) -> Self {
        self.click = cx.clicks().then(|| HintRow {
            label: t("sensor.hint.click"),
            value: target(),
            detail: None,
        });
        self
    }

    /// It as one line, which screen readers read.
    pub fn spoken(&self) -> String {
        let named = |i: usize, value: &String| match &self.heads {
            Some(heads) => format!("{} {value}", heads[i]),
            None => value.clone(),
        };
        let row = |row: &HintRow| {
            let detail = row.detail.as_ref().map(|detail| named(1, detail));
            let values = [Some(named(0, &row.value)), detail];
            let values: Vec<String> = values.into_iter().flatten().collect();
            format!("{}: {}", row.label, values.join(", "))
        };
        let lines = [Some(self.title.clone()), self.note.clone()];
        let click = self.click.as_ref();
        let click = click.map(|click| format!("{}: {}", click.label, click.value));
        let rows = self.rows.iter().map(row).chain(click);
        let lines: Vec<String> = lines.into_iter().flatten().chain(rows).collect();
        lines.join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sensors::test_support::Harness;

    #[test]
    fn a_block_is_read_as_one_line() {
        let block = HintBlock::new("Page file")
            .note("On two drives")
            .usage(1 << 29, 1 << 30, 50.0, Numbers::default())
            .click(&Harness::new().ctx(), || "Task Manager".into());
        assert_eq!(
            block.spoken(),
            "Page file, On two drives, Used: 512.0 MiB, 50%, Left: 512.0 MiB, 50%, \
             Total: 1.0 GiB, Click: Task Manager"
        );
    }

    #[test]
    fn a_row_holds_the_values_that_are_known() {
        let some = |s: &str| Some(s.to_owned());
        let block = HintBlock::new("Link")
            .facts("Both".into(), [some("1"), some("2")])
            .facts("Second".into(), [None, some("2")])
            .facts("Neither".into(), [None, None]);
        assert_eq!(block.spoken(), "Link, Both: 1, 2, Second: 2");
    }

    #[test]
    fn the_shares_of_used_and_left_add_up_to_100() {
        for (share, shares) in [
            (7.5, ["8%", "92%"]),
            (0.0, ["0%", "100%"]),
            (f64::NAN, ["0%"; 2]),
        ] {
            let block = HintBlock::new("").usage(1, 2, share, Numbers::default());
            let shown = [0, 1].map(|i| block.rows[i].detail.clone().expect("a share"));
            assert_eq!(shown, shares);
        }
    }

    #[test]
    fn apps_and_addresses_are_named_by_what_tells_them_apart() {
        for (app, name) in [
            (r"C:\Tools\procexp64.exe", "procexp64"),
            ("notepad.exe", "notepad"),
            ("outlookcal:", "outlookcal:"),
            (
                "https://calendar.example.com/me?day=1",
                "calendar.example.com",
            ),
            ("HTTP://me:secret@example.com#today", "example.com"),
            ("https:///", "https:///"),
            ("file:///C:/cal.html", "file:///C:/cal.html"),
            ("obsidian://open?vault=x", "obsidian://open?vault=x"),
        ] {
            assert_eq!(app_name(app), name);
        }
    }
}

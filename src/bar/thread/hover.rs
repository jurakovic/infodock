//! The hover hint on the bar thread: shows and hides it as [`Hover`] decides, by its sensor.

use super::*;

impl BarLogic {
    /// Closes the hint now and cancels its delay.
    pub(super) fn dismiss_hint(&mut self, window: &dyn BarWindow) {
        let step = self.hover.dismiss();
        self.apply_hint(window, step);
    }

    /// The pointer moved on sensor `id`, or the focus ring came to it, or either is on none:
    /// its hint follows.
    pub(super) fn hint_over(&mut self, window: &dyn BarWindow, mover: Mover, id: Option<&str>) {
        let env = sensor_env!(self, false);
        let popups = &self.settings.popups;
        let step = self.hover.over(
            mover,
            id.filter(|_| self.settings.popups_enabled),
            |id| self.sensors.hint(id, &env).is_some(),
            popups.show_delay(),
            popups.hide_delay(),
        );
        self.apply_hint(window, step);
    }

    /// Carries out what the hover logic decided.
    pub(super) fn apply_hint(&mut self, window: &dyn BarWindow, step: Step) {
        match step {
            Step::Idle => {}
            Step::Show(id) => {
                if !self.show_hint(window, &id) {
                    self.hover.nothing_shown();
                    window.hide_hint();
                }
            }
            Step::Hide => {
                window.set_timer(TimerId::Hint, None);
                window.hide_hint();
            }
            Step::Wait(delay) => window.set_timer(TimerId::Hint, Some(delay)),
            Step::StopWaiting => window.set_timer(TimerId::Hint, None),
        }
    }

    /// Sensor `id`'s place on the screen, for placing its hint or popup; `None` before the bar
    /// is placed or without that sensor.
    pub(super) fn anchor(&self, id: &str) -> Option<Anchor> {
        let geometry = self.geometry.as_ref()?;
        let (x, width) = self.sensors.place_of(id)?;
        let scale = geometry.scale as f32;
        let logical = |r: Rect| {
            RectF::new(
                r.left as f32 / scale,
                r.top as f32 / scale,
                r.right as f32 / scale,
                r.bottom as f32 / scale,
            )
        };
        let bar = logical(geometry.rect);
        Some(Anchor {
            rect: RectF::new(bar.left + x, bar.top, bar.left + x + width, bar.bottom),
            bar,
            monitor: logical(geometry.monitor.bounds),
            scale,
            edge: geometry.edge,
        })
    }

    /// Shows (or updates) sensor `id`'s hint above or below it; `false` if
    /// it has none.
    pub(super) fn show_hint(&self, window: &dyn BarWindow, id: &str) -> bool {
        let env = sensor_env!(self, false);
        let (Some(content), Some(anchor)) = (self.sensors.hint(id, &env), self.anchor(id)) else {
            return false;
        };
        // What screen readers read of it.
        let name = match &content {
            crate::sensors::HintContent::Text(text) => hint::spoken(text),
            crate::sensors::HintContent::Block(block) => block.spoken(),
        };
        let Some(hint) = Prepared::new(content, self.text.as_ref(), &anchor, &self.theme) else {
            return false;
        };
        let theme = &self.theme;
        let fade = anim::time(ANSWER, self.animate);
        window.show_hint(hint.rect(), anchor.scale, &name, fade, &mut |canvas| {
            hint.paint(canvas, theme);
        });
        true
    }

    /// Redraws a shown hint, whose sensor or theme may have changed (live).
    pub(super) fn refresh_hint(&mut self, window: &dyn BarWindow) {
        if !self.settings.popups_enabled {
            self.dismiss_hint(window);
            return;
        }
        if let Some(id) = self.hover.shown().map(str::to_owned) {
            // The hint is placed by its sensor, which may have moved: place the sensors now
            // rather than at the next paint.
            self.sensors
                .refresh_layout(&layout_ctx!(self, self.sensors.scale()));
            if !self.show_hint(window, &id) {
                self.hover.nothing_shown();
                window.hide_hint();
            }
        }
    }

    /// After samples or wake-ups changed what sensors show: the open hint is rebuilt only when
    /// its own sensor changed or moved, so an open calendar is not laid out again for every
    /// CPU sample.
    pub(super) fn refresh_changed_hint(&mut self, window: &dyn BarWindow) {
        let Some(id) = self.hover.shown().map(str::to_owned) else {
            return;
        };
        let changed = self.sensors.is_dirty(&id);
        let before = self.sensors.place_of(&id);
        self.sensors
            .refresh_layout(&layout_ctx!(self, self.sensors.scale()));
        if changed || self.sensors.place_of(&id) != before {
            self.refresh_hint(window);
        }
    }
}

//! A typed value for a slider (issue 749): a click on a slider's value opens a small field over
//! it. Enter, or a click elsewhere, sets the value, clamped to the slider's range and step; Esc
//! leaves it as it was.

use flexdrum_imaging::knobs::{KnobId, knob};
use gpui_kit::component::Sizable;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::*;

use super::Workspace;
use super::testid::tid;
use crate::doc::Step;
use crate::theme::{TextRole, TextRoleExt, palette};

/// Width of the field that opens on a value.
const ENTRY_W: f32 = 72.;

/// The open field: which knob it sets, on which picture, and the field itself.
pub(super) struct ValueEntry {
    knob: KnobId,
    /// The id of the picture whose value the field shows. If another picture is selected
    /// before Enter, the field closes with no change.
    doc: Option<u64>,
    /// The text the field opened with. Unchanged text sets nothing, so a click in and out does
    /// not snap an off-step value (Temperature from the color balance) to the step.
    start: String,
    input: Entity<InputState>,
    _sub: Subscription,
}

impl Workspace {
    /// Opens the field for knob `id`, with its value selected, ready to type over.
    pub(super) fn open_value_entry(
        &mut self,
        id: KnobId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let k = knob(id);
        let v = self.sliders[&id].read(cx).value().start();
        let text = k.format.edit_text(v);
        let input = cx.new(|cx| InputState::new(window, cx).default_value(text.clone()));
        let sub = cx.subscribe_in(
            &input,
            window,
            |this: &mut Self, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.commit_value_entry(window, cx);
                }
            },
        );
        input.update(cx, |st, cx| {
            st.focus(window, cx);
            st.select_all(window, cx);
        });
        let doc = self.selected_doc_id();
        self.value_entry = Some(ValueEntry {
            knob: id,
            doc,
            start: text,
            input,
            _sub: sub,
        });
        cx.notify();
    }

    /// After a click on a control that takes no focus itself: sets a value that is being typed,
    /// as a click anywhere else does, and gives the focus to the workspace, so its shortcuts work.
    pub(super) fn clicked_elsewhere(
        &mut self,
        e: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !e.is_keyboard() {
            self.commit_value_entry(window, cx);
            window.focus(&self.focus, cx);
        }
    }

    /// Sets the typed value and closes the field. Text that is not a number changes nothing.
    fn commit_value_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = self.value_entry.take() else {
            return;
        };
        let k = knob(e.knob);
        let text = e.input.read(cx).value();
        let typed = (text.trim() != e.start && e.doc == self.selected_doc_id())
            .then(|| k.format.parse(&text))
            .flatten();
        window.focus(&self.focus, cx);
        if let Some(v) = typed {
            let v = k.fit(v);
            self.sliders[&e.knob].update(cx, |st, cx| st.set_value(v, window, cx));
            self.apply_knob(e.knob, Step::New, cx);
        }
        cx.notify();
    }

    fn selected_doc_id(&self) -> Option<u64> {
        self.selected.and_then(|i| self.docs.get(i)).map(|d| d.id)
    }

    /// Esc: closes the field without a change. False when no field was open.
    fn cancel_value_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.value_entry.take().is_none() {
            return false;
        }
        window.focus(&self.focus, cx);
        cx.notify();
        true
    }

    /// The value slot of knob `id`'s row: its value as text that opens the field on a click, or
    /// the open field.
    pub(super) fn knob_value(
        &self,
        id: KnobId,
        test_id: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(e) = self.value_entry.as_ref().filter(|e| e.knob == id) {
            // Esc reaches the field first, and the field lets it go no further as Cancel: catch
            // it on the way down.
            return tid(
                format_args!("value-entry-{test_id}"),
                // Wider than the value slot so a typed number fits; it overlaps the track.
                div()
                    .w(px(ENTRY_W))
                    .flex_shrink_0()
                    // The slider under it must not take a double-click on the text.
                    .occlude()
                    .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                        if ev.keystroke.key == "escape" {
                            cx.stop_propagation();
                            this.cancel_value_entry(window, cx);
                        }
                    }))
                    .child(Input::new(&e.input).xsmall()),
            )
            .into_any_element();
        }
        let p = palette(cx);
        let k = knob(id);
        let shown = k.format.show(self.sliders[&id].read(cx).value().start());
        tid(
            format_args!("value-{test_id}"),
            div()
                .id(SharedString::from(format!("value-{test_id}")))
                .text_role(TextRole::Caption, cx)
                .numeric()
                .text_color(p.muted)
                .cursor_text()
                .hover(|d| d.text_color(p.fg))
                .child(shown)
                .on_click(
                    cx.listener(move |this, _, window, cx| this.open_value_entry(id, window, cx)),
                ),
        )
        .into_any_element()
    }

    /// The part of the state dump about the field.
    pub(super) fn value_entry_state(&self, cx: &App) -> String {
        match &self.value_entry {
            Some(e) => format!(
                "value entry: {} {:?}\n",
                knob(e.knob).test_id,
                e.input.read(cx).value().to_string()
            ),
            None => "value entry: none\n".into(),
        }
    }
}

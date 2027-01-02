//! One line of text. The caret always stays at the end, which is enough for a search.
use crate::view::Theme;
use gpui::{
    Bounds, Context, ElementInputHandler, EntityInputHandler, EventEmitter, FocusHandle, KeyDownEvent, MouseButton, Pixels,
    Point, Role, UTF16Selection, Window, canvas, div, prelude::*, px,
};
use std::ops::Range;

pub(crate) struct TextField {
    text: String,
    /// What an input method is still composing, like an accent that waits for its letter.
    marked: Option<Range<usize>>,
    label: &'static str,
    focus: FocusHandle,
}

/// Return was pressed, or the text was cleared.
pub(crate) struct Submitted;

impl EventEmitter<Submitted> for TextField {}

impl TextField {
    pub fn new(label: &'static str, cx: &mut Context<Self>) -> Self {
        Self { text: String::new(), marked: None, label, focus: cx.focus_handle().tab_stop(true) }
    }

    pub fn text(&self) -> &str {
        self.text.trim()
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.text.clear();
        self.marked = None;
        cx.emit(Submitted);
        cx.notify();
    }

    /// Byte positions of a range that the system counts in UTF-16.
    fn bytes(&self, range: &Range<usize>) -> Range<usize> {
        let at = |wanted: usize| {
            let mut count = 0;
            let found = self.text.char_indices().find(|(_, letter)| {
                let here = count >= wanted;
                count += letter.len_utf16();
                here
            });
            found.map_or(self.text.len(), |(index, _)| index)
        };
        at(range.start)..at(range.end).max(at(range.start))
    }

    fn utf16(&self, range: &Range<usize>) -> Range<usize> {
        let count = |end: usize| self.text[..end].encode_utf16().count();
        count(range.start)..count(range.end)
    }

    fn replace(&mut self, range: Option<Range<usize>>, text: &str) -> Range<usize> {
        let range = range.map(|range| self.bytes(&range)).or(self.marked.take()).unwrap_or(self.text.len()..self.text.len());
        let text: String = text.chars().map(|letter| if letter.is_control() { ' ' } else { letter }).collect();
        self.text.replace_range(range.clone(), &text);
        range.start..range.start + text.len()
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        match key.key.as_str() {
            _ if self.marked.is_some() => return, // belongs to the input method
            "enter" => cx.emit(Submitted),
            "backspace" if key.modifiers.secondary(cx) => self.clear(cx),
            "backspace" => {
                self.text.pop();
                if self.text.is_empty() {
                    cx.emit(Submitted);
                }
            }
            "v" if key.modifiers.secondary(cx) => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.replace(None, &text);
                }
            }
            _ => return,
        }
        window.notify_text_input_changed(&self.focus);
        cx.stop_propagation();
        cx.notify();
    }
}

impl EntityInputHandler for TextField {
    fn text_for_range(&mut self, range: Range<usize>, adjusted: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        let range = self.bytes(&range);
        adjusted.replace(self.utf16(&range));
        Some(self.text[range].to_owned())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let end = self.text.len();
        Some(UTF16Selection { range: self.utf16(&(end..end)), reversed: false })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|range| self.utf16(range))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }

    fn replace_text_in_range(&mut self, range: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        self.replace(range, text);
        self.marked = None;
        cx.notify();
    }

    fn replace_and_mark_text_in_range(&mut self, range: Option<Range<usize>>, text: &str, _: Option<Range<usize>>, _: &mut Window, cx: &mut Context<Self>) {
        let new = self.replace(range, text);
        self.marked = Some(new).filter(|new| !new.is_empty());
        cx.notify();
    }

    fn bounds_for_range(&mut self, _: Range<usize>, bounds: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        Some(bounds)
    }

    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}

impl Render for TextField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(window);
        let focused = self.focus.is_focused(window);
        let (focus, field) = (self.focus.clone(), cx.entity());
        // Hands what is typed to this field.
        let input = canvas(|_, _, _| (), move |bounds, _, window, cx| window.handle_input(&focus, ElementInputHandler::new(bounds, field), cx));
        div()
            .id("search")
            .debug_selector(|| "search".into())
            .role(Role::TextInput)
            .aria_label(self.label)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(MouseButton::Left, cx.listener(|field, _, window, cx| window.focus(&field.focus, cx)))
            .relative()
            .flex_1()
            .min_w_0()
            .h(px(26.))
            .px_2()
            .flex()
            .items_center()
            .overflow_hidden()
            // Long text shows its end, where the caret is.
            .when(!self.text.is_empty(), |field| field.justify_end())
            .rounded(px(7.))
            .bg(theme.card)
            .border_1()
            .border_color(if focused { theme.soft } else { theme.line })
            .cursor_text()
            .child(input.absolute().size_full())
            .child(
                div()
                    .flex_none()
                    .min_w_full()
                    .flex()
                    .items_center()
                    .whitespace_nowrap()
                    .child(self.text.clone())
                    .when(focused, |line| line.child(div().w(px(1.)).h(px(15.)).bg(theme.text)))
                    .when(self.text.is_empty(), |line| line.child(div().text_color(theme.soft).child(self.label))),
            )
    }
}

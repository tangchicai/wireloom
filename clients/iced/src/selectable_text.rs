//! Read-only, borderless, non-blinking selectable text widget for Iced 0.14.
//!
//! Uses `iced::advanced::text::Editor` directly so chat messages and code blocks retain
//! full character-level drag selection, double/triple-click selection, Ctrl+C copy, and
//! inline Markdown highlighting — with ZERO outer box border, ZERO blinking caret, and
//! ZERO 500ms idle redraw timers.

use std::cell::RefCell;
use std::ops::DerefMut;

use iced::advanced::layout;
use iced::advanced::mouse;
use iced::advanced::renderer::{self, Renderer as _};
use iced::advanced::text::editor::{Action, Editor as EditorTrait, Motion, Selection};
use iced::advanced::text::highlighter::{self, Highlighter, PlainText};
use iced::advanced::text::{LineHeight, Renderer as TextRenderer, Wrapping};
use iced::advanced::widget::{self, Tree, Widget};
use iced::advanced::{Clipboard, Layout, Shell};
use iced::keyboard::{self, Key};
use iced::{Color, Element, Event, Font, Length, Padding, Pixels, Point, Rectangle, Size, Theme, Vector};

type DefaultEditor = <iced::Renderer as TextRenderer>::Editor;

pub struct SelectableContent {
    editor: RefCell<DefaultEditor>,
}

impl SelectableContent {
    pub fn with_text(text: &str) -> Self {
        Self {
            editor: RefCell::new(DefaultEditor::with_text(text)),
        }
    }

    pub fn selected_text(&self) -> Option<String> {
        self.editor.borrow().copy().filter(|s| !s.is_empty())
    }
}

struct State<H: Highlighter> {
    dragging: bool,
    has_selection: bool,
    last_click: Option<mouse::Click>,
    highlighter: RefCell<H>,
    highlighter_settings: H::Settings,
}

pub struct SelectableText<'a, H = PlainText, Message = ()>
where
    H: Highlighter,
{
    content: &'a SelectableContent,
    font: Option<Font>,
    size: Pixels,
    line_height: LineHeight,
    padding: Padding,
    color: Color,
    selection_color: Color,
    highlighter_settings: H::Settings,
    highlighter_format: fn(&H::Highlight, &Theme) -> highlighter::Format<Font>,
    _marker: std::marker::PhantomData<Message>,
}

impl<'a, Message> SelectableText<'a, PlainText, Message> {
    pub fn new(content: &'a SelectableContent) -> Self {
        Self {
            content,
            font: None,
            size: Pixels(13.0),
            line_height: LineHeight::default(),
            padding: Padding::from(0.0),
            color: Color::from_rgb(0.90, 0.94, 0.99),
            selection_color: Color::from_rgba(0.22, 0.74, 0.97, 0.32),
            highlighter_settings: (),
            highlighter_format: |_, _| highlighter::Format::default(),
            _marker: std::marker::PhantomData,
        }
    }
}

impl<'a, H: Highlighter, Message> SelectableText<'a, H, Message> {
    pub fn font(mut self, font: Font) -> Self {
        self.font = Some(font);
        self
    }

    pub fn size(mut self, size: impl Into<Pixels>) -> Self {
        self.size = size.into();
        self
    }

    pub fn padding(mut self, padding: impl Into<Padding>) -> Self {
        self.padding = padding.into();
        self
    }

    pub fn color(mut self, color: Color) -> Self {
        self.color = color;
        self
    }

    pub fn highlight_with<H2: Highlighter>(
        self,
        settings: H2::Settings,
        to_format: fn(&H2::Highlight, &Theme) -> highlighter::Format<Font>,
    ) -> SelectableText<'a, H2, Message> {
        SelectableText {
            content: self.content,
            font: self.font,
            size: self.size,
            line_height: self.line_height,
            padding: self.padding,
            color: self.color,
            selection_color: self.selection_color,
            highlighter_settings: settings,
            highlighter_format: to_format,
            _marker: std::marker::PhantomData,
        }
    }
}

impl<H, Message> Widget<Message, Theme, iced::Renderer> for SelectableText<'_, H, Message>
where
    H: Highlighter + 'static,
    H::Settings: PartialEq + Clone,
{
    fn tag(&self) -> widget::tree::Tag {
        widget::tree::Tag::of::<State<H>>()
    }

    fn state(&self) -> widget::tree::State {
        widget::tree::State::new(State {
            dragging: false,
            has_selection: false,
            last_click: None,
            highlighter: RefCell::new(H::new(&self.highlighter_settings)),
            highlighter_settings: self.highlighter_settings.clone(),
        })
    }

    fn size(&self) -> Size<Length> {
        Size {
            width: Length::Fill,
            height: Length::Shrink,
        }
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let state = tree.state.downcast_mut::<State<H>>();
        if state.highlighter_settings != self.highlighter_settings {
            state.highlighter.borrow_mut().update(&self.highlighter_settings);
            state.highlighter_settings = self.highlighter_settings.clone();
        }
        let limits = limits.width(Length::Fill).height(Length::Shrink);
        let font = self.font.unwrap_or_else(|| renderer.default_font());
        let mut editor = self.content.editor.borrow_mut();
        editor.update(
            limits.shrink(self.padding).max(),
            font,
            self.size,
            self.line_height,
            Wrapping::WordOrGlyph,
            state.highlighter.borrow_mut().deref_mut(),
        );
        let min_bounds = editor.min_bounds();
        let height = (min_bounds.height + self.padding.y()).max(16.0);
        layout::Node::new(Size::new(limits.max().width, height))
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State<H>>();
        let bounds = layout.bounds();

        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if let Some(rel) = cursor.position_in(bounds) {
                    let pos = rel - Vector::new(self.padding.left, self.padding.top);
                    let click = mouse::Click::new(pos, mouse::Button::Left, state.last_click);
                    state.last_click = Some(click);
                    let mut editor = self.content.editor.borrow_mut();
                    match click.kind() {
                        mouse::click::Kind::Single => {
                            editor.perform(Action::Click(pos));
                            state.dragging = true;
                        }
                        mouse::click::Kind::Double => {
                            editor.perform(Action::SelectWord);
                            state.dragging = false;
                        }
                        mouse::click::Kind::Triple => {
                            editor.perform(Action::SelectLine);
                            state.dragging = false;
                        }
                    }
                    state.has_selection = true;
                    shell.request_redraw();
                } else if state.has_selection {
                    let mut editor = self.content.editor.borrow_mut();
                    editor.perform(Action::Move(Motion::DocumentStart));
                    state.has_selection = false;
                    state.dragging = false;
                    shell.request_redraw();
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                if state.dragging
                    && let Some(pos_abs) = cursor.position()
                {
                    let pos = Point::new(
                        (pos_abs.x - bounds.x - self.padding.left).max(0.0),
                        (pos_abs.y - bounds.y - self.padding.top).max(0.0),
                    );
                    self.content.editor.borrow_mut().perform(Action::Drag(pos));
                    state.has_selection = true;
                    shell.request_redraw();
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                state.dragging = false;
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                key, modifiers, ..
            }) if state.has_selection && modifiers.command() => {
                if matches!(key.as_ref(), Key::Character("c") | Key::Character("C")) {
                    if let Some(selected) = self.content.editor.borrow().copy()
                        && !selected.is_empty()
                    {
                        clipboard.write(iced::advanced::clipboard::Kind::Standard, selected);
                        shell.capture_event();
                    }
                }
            }
            _ => {}
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let text_bounds = bounds.shrink(self.padding);
        let state = tree.state.downcast_ref::<State<H>>();
        let font = self.font.unwrap_or_else(|| renderer.default_font());
        let mut editor = self.content.editor.borrow_mut();

        editor.highlight(
            font,
            state.highlighter.borrow_mut().deref_mut(),
            |hl| (self.highlighter_format)(hl, theme),
        );

        let translation = text_bounds.position() - Point::ORIGIN;
        if state.has_selection
            && let Selection::Range(ranges) = editor.selection()
        {
            for range in ranges
                .into_iter()
                .filter_map(|r| text_bounds.intersection(&(r + translation)))
            {
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: range,
                        ..renderer::Quad::default()
                    },
                    self.selection_color,
                );
            }
        }

        renderer.fill_editor(&*editor, text_bounds.position(), self.color, text_bounds);
    }

    fn mouse_interaction(
        &self,
        _tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        if cursor.is_over(layout.bounds()) {
            mouse::Interaction::Text
        } else {
            mouse::Interaction::default()
        }
    }
}

impl<'a, H, Message> From<SelectableText<'a, H, Message>> for Element<'a, Message>
where
    H: Highlighter + 'static,
    H::Settings: PartialEq + Clone,
    Message: 'a,
{
    fn from(w: SelectableText<'a, H, Message>) -> Self {
        Element::new(w)
    }
}

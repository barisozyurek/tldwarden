//! The small windows of install, update and uninstall. Without the Windows App Runtime they fall back to
//! native message boxes.

use crate::locales::t;
use crate::{ui, win};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use windows_reactor::*;

const WIDTH: f64 = 440.0;
/// Characters of body text on one line, roughly, for sizing the window to its content.
const LINE_CHARS: usize = 52;
const LINE_HEIGHT: f64 = 20.0;
const DETAILS_HEADER: f64 = 60.0;
const DETAILS_BODY: f64 = 130.0;
const FOCUS_RETRY: Duration = Duration::from_millis(50);
const ESCAPE: u32 = 0x1B;

/// WinUI starts only once per process.
static STARTED: AtomicBool = AtomicBool::new(false);
static ACCEPTED: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Default, PartialEq)]
struct Content {
    heading: String,
    text: String,
    /// The button that accepts; without it the window only reports.
    action: Option<String>,
    /// Replaces "Cancel" or "Close" on the other button.
    safe_label: Option<String>,
    /// Paths and errors, shown only on request; may be empty.
    details: String,
    /// Offered as "Open folder"; may be empty.
    folder: String,
}

#[derive(Clone)]
enum Message {
    Focus,
    Accept,
    Close,
    OpenFolder,
    Details(bool),
    Done,
}

struct Dialog {
    content: Content,
    /// The harmless button, usually Cancel or Close. It has the focus when the window opens.
    safe: ElementRef<Button>,
    tries: u32,
    expanded: bool,
    _focus: ComponentTimer,
}

/// Shows the window; false means it could not be shown.
fn show(content: Content) -> bool {
    !STARTED.swap(true, Ordering::Relaxed)
        && win::runtime_available()
        && App::run_component::<Dialog>(content).is_ok()
}

/// Asks before doing something that cannot be undone; closing or Esc means no.
pub fn ask(heading: &str, text: &str, action: &str) -> bool {
    ask_with(heading, text, action, t().cancel)
}

/// `ask` with a label of its own for the button that says no.
pub fn ask_with(heading: &str, text: &str, action: &str, other: &str) -> bool {
    let content = Content {
        heading: heading.into(),
        text: text.into(),
        action: Some(action.into()),
        safe_label: Some(other.into()),
        ..Default::default()
    };
    if show(content) {
        ACCEPTED.load(Ordering::Relaxed)
    } else {
        win::confirm(&format!("{heading}\n\n{text}"))
    }
}

/// Reports a problem in plain words; paths and errors go into `details`.
pub fn tell(heading: &str, text: &str, details: &str, folder: &str) {
    let content = Content {
        heading: heading.into(),
        text: text.into(),
        details: details.into(),
        folder: folder.into(),
        ..Default::default()
    };
    // A process that already showed a window hands the report to a new one.
    let theme = win::theme_name();
    let args = ["--notice", heading, text, details, folder, theme];
    if STARTED.load(Ordering::Relaxed) && win::spawn_self(&args).is_ok() {
        return;
    }
    if !show(content) {
        let details = if details.is_empty() {
            String::new()
        } else {
            format!("\n\n{details}")
        };
        win::message_box(&format!("{heading}\n\n{text}{details}"));
    }
}

impl Dialog {
    /// The client height that fits the content.
    fn height(&self) -> f64 {
        let lines: usize = self
            .content
            .text
            .lines()
            .map(|line| line.chars().count().div_ceil(LINE_CHARS).max(1))
            .sum();
        let details = match (self.content.details.is_empty(), self.expanded) {
            (true, _) => 0.0,
            (false, false) => DETAILS_HEADER,
            (false, true) => DETAILS_HEADER + DETAILS_BODY,
        };
        // Margins, heading, gaps and buttons around the text.
        (116.0 + lines as f64 * LINE_HEIGHT + details) * win::text_scale()
    }
}

impl Component for Dialog {
    type Input = Content;
    type Message = Message;

    fn create(content: &Content, context: &ComponentContext<Self>) -> Self {
        Self {
            content: content.clone(),
            safe: ElementRef::new(),
            tries: 0,
            expanded: false,
            _focus: context.set_timeout(FOCUS_RETRY, Message::Focus),
        }
    }

    fn update(&mut self, message: Message, context: &ComponentContext<Self>) {
        match message {
            Message::Focus => {
                let _ = context.run_window(|window| {
                    win::set_window_icon(window.as_raw());
                    Message::Done
                });
                self.tries += 1;
                // Focus can only be set once the window is up.
                if (!self.safe.request_focus() || self.tries < 4) && self.tries < 40 {
                    self._focus = context.set_timeout(FOCUS_RETRY, Message::Focus);
                }
            }
            Message::Accept | Message::Close => {
                ACCEPTED.store(matches!(message, Message::Accept), Ordering::Relaxed);
                let _ = context.run_window(|window| {
                    win::close_window(window.as_raw());
                    Message::Done
                });
            }
            Message::OpenFolder => {
                win::open(&self.content.folder);
                let _ = context.run_window(|window| {
                    win::close_window(window.as_raw());
                    Message::Done
                });
            }
            Message::Details(expanded) => self.expanded = expanded,
            Message::Done => {}
        }
    }

    fn view(&self, _: &Content, context: &mut ViewContext<Self>) -> View {
        context.window_title(win::window_title());
        let height = self.height();
        let mut visuals = WindowVisuals::new()
            .backdrop(SystemBackdrop::Mica)
            .theme(win::window_theme(win::theme()))
            .client_size(WIDTH, height)
            .constraints(WindowConstraints {
                min_width: Some(WIDTH),
                min_height: Some(height),
                max_width: Some(WIDTH),
                max_height: Some(height),
            });
        visuals = visuals.minimizable(false).maximizable(false);
        if let Some((x, y)) = win::centred(WIDTH, height) {
            visuals = visuals.initial_position(ScreenPoint { x, y });
        }
        context.window_visuals(visuals);
        let sender = context.sender();
        let escape = RoutedCallback::new(move |key: KeyEventInfo| {
            let escape = key.key.0 == ESCAPE;
            if escape {
                let _ = sender.send(Message::Close);
            }
            escape
        });
        let (accept, safe_label): (View, &str) = match &self.content.action {
            Some(action) => (
                ui::button()
                    .style(ButtonStyle::Accent)
                    .on_click(context.message(Message::Accept))
                    .content(action.as_str())
                    .into(),
                t().cancel,
            ),
            None if !self.content.folder.is_empty() => (
                ui::button()
                    .on_click(context.message(Message::OpenFolder))
                    .content(t().open_folder)
                    .into(),
                t().close,
            ),
            None => (StackPanel::new().into(), t().close),
        };
        let safe = ui::button()
            .element_ref(&self.safe)
            .on_click(context.message(Message::Close))
            .content(self.content.safe_label.as_deref().unwrap_or(safe_label));
        let details: View = if self.content.details.is_empty() {
            StackPanel::new().into()
        } else {
            Expander::new()
                .horizontal_content_alignment(HorizontalAlignment::Stretch)
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .on_is_expanded_changed(context.callback(Message::Details))
                .header(t().details)
                .content(
                    ScrollViewer::new().height(DETAILS_BODY - 40.0).content(
                        TextBlock::new()
                            .text(&self.content.details)
                            .font_size(12.0)
                            .is_text_selection_enabled(true)
                            .text_wrapping(TextWrapping::Wrap),
                    ),
                )
                .into()
        };
        Border::new()
            .on_preview_key_down(escape)
            .content(
                Grid::new()
                    .margin(Thickness::new(24.0, 12.0, 24.0, 20.0))
                    .rows([
                        GridLength::Auto,
                        GridLength::Auto,
                        GridLength::STAR,
                        GridLength::Auto,
                    ])
                    .row_spacing(8.0)
                    .children((
                        TextBlock::new()
                            .text(&self.content.heading)
                            .font_size(18.0)
                            .font_weight(FontWeight::SEMI_BOLD)
                            .text_wrapping(TextWrapping::Wrap),
                        TextBlock::new()
                            .grid_row(1)
                            .text(&self.content.text)
                            .text_wrapping(TextWrapping::Wrap),
                        Border::new()
                            .grid_row(2)
                            .vertical_alignment(VerticalAlignment::Top)
                            .content(details),
                        StackPanel::new()
                            .grid_row(3)
                            .orientation(Orientation::Horizontal)
                            .horizontal_alignment(HorizontalAlignment::Right)
                            .spacing(8.0)
                            .children((accept, safe)),
                    )),
            )
            .into()
    }
}
